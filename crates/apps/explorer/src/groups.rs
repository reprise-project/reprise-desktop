//! Show in Groups: a folder's items under headings by the sort column. Name groups by first
//! letter in ranges, Type by type, Size in bands with the folders apart, the dates by age from
//! today and by year before this one, Artist and Album by the tag, Length in spans, Date Taken by age and Dimensions by
//! the size, the folders apart and the files not read yet after the rest. Groups come in the sort's direction, and within each the items keep
//! the sort's order.

use crate::mediaprobe::MediaProbes;
use crate::place::{folder_of, row_rank, sized, sort_order};
use crate::space::Spaces;
use reprisefs::listing::Item;
use reprisefs::locale;
use reprisekit::controls::shellview::Field;
use reprisekit::names::{NaturalKey, fold_char, folded_key, natural_key, whole_letters};
use reprisekit::tr;
use std::path::PathBuf;
use std::time::Duration;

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
    /// A song or picture column's: folders first, then by what was read. `late` is
    /// [`sort_order`]'s `unread == asc`, so the files not read yet follow the rest either way.
    Song {
        file: bool,
        late: bool,
        by: SongGroup,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SongGroup {
    /// The tag folded as names compare, so "ABBA" and "Abba" share a group; blank for a file
    /// without one.
    Tag(NaturalKey),
    Length(Span),
    /// None for a file with no date taken.
    Taken(Option<Age>),
    /// The pixel count, then the width and height; None for a file with no size read.
    Dimensions(Option<(u64, u32, u32)>),
    Unread,
}

/// A length's span, shortest first; Unknown for a file with none (not a sound or video file, or
/// read without one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Span {
    Unknown,
    UnderAMinute,
    UnderFive,
    UnderTen,
    UnderHalfHour,
    UnderAnHour,
    Longer,
}

/// The upper bound, exclusive, of each span from Under a minute to Under an hour in seconds.
const SPANS: [(u64, Span); 5] = [
    (60, Span::UnderAMinute),
    (5 * 60, Span::UnderFive),
    (10 * 60, Span::UnderTen),
    (30 * 60, Span::UnderHalfHour),
    (60 * 60, Span::UnderAnHour),
];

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
    /// No time is known.
    LongAgo,
    /// A year before those the other ages reach into.
    Year(i32),
    EarlierThisYear,
    LastMonth,
    EarlierThisMonth,
    LastWeek,
    EarlierThisWeek,
    Yesterday,
    Today,
    /// Tomorrow or after, by a wrong clock.
    Later,
}

/// Where each [`Age`] from Later to Earlier this year starts, local time, newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ages([(i64, Age); 8]);

impl Ages {
    /// The ages at `now`, the week starting on `first_weekday` (0 for Sunday).
    pub fn at(now: i64, first_weekday: u32) -> Ages {
        let tm = locale::localtime(now);
        let (y, mo, d) = (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday);
        let back = ((tm.tm_wday as u32 + 7 - first_weekday % 7) % 7) as i32;
        let day = |mo: i32, d: i32| locale::mktime(y, mo, d, 0, 0, 0);
        Ages([
            (day(mo, d + 1), Age::Later),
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

    /// The newest age whose start `t` is at or past, else its year; no time is long ago.
    pub fn of(&self, t: Option<i64>) -> Age {
        let Some(t) = t else { return Age::LongAgo };
        (self.0.iter()).find(|(start, _)| t >= *start).map_or_else(
            || Age::Year(locale::localtime(t).tm_year + 1900),
            |(_, age)| *age,
        )
    }
}

/// `it`'s heading in a view sorted by `field`, a song column's from what `media` has read in the
/// direction `asc`; None for a column that doesn't group.
pub(crate) fn heading(
    it: &Item,
    field: Field,
    asc: bool,
    ages: &Ages,
    media: &MediaProbes,
) -> Option<Heading> {
    let song = media.of(it);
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
        Field::Artist | Field::Album | Field::Length => {
            let unread = media.unread(it);
            Heading::Song {
                file: !it.is_folder(),
                late: unread == asc,
                by: match field {
                    _ if unread => SongGroup::Unread,
                    Field::Length => SongGroup::Length(span(song.and_then(|m| m.length))),
                    _ => SongGroup::Tag(folded_key(song_tag(field, song).unwrap_or(""))),
                },
            }
        }
        Field::Taken | Field::Dimensions => {
            let unread = media.unread_picture(it);
            Heading::Song {
                file: !it.is_folder(),
                late: unread == asc,
                by: match field {
                    _ if unread => SongGroup::Unread,
                    Field::Taken => {
                        let taken = song.and_then(|m| m.taken);
                        SongGroup::Taken(taken.map(|t| ages.of(Some(t))))
                    }
                    _ => SongGroup::Dimensions(
                        (song.and_then(|m| m.dimensions))
                            .map(|(w, h)| (u64::from(w) * u64::from(h), w, h)),
                    ),
                },
            }
        }
        Field::Total | Field::Free | Field::Track | Field::Title => return None,
    })
}

/// A song's artist or album as `field` asks.
fn song_tag(field: Field, media: Option<&reprisefs::media::Media>) -> Option<&str> {
    let m = media?;
    match field {
        Field::Artist => m.artist.as_deref(),
        _ => m.album.as_deref(),
    }
}

fn span(length: Option<Duration>) -> Span {
    let Some(secs) = length.map(|l| l.as_secs()) else {
        return Span::Unknown;
    };
    (SPANS.iter())
        .find(|(below, _)| secs < *below)
        .map_or(Span::Longer, |(_, s)| *s)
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

fn age_title(age: Age) -> String {
    if let Age::Year(year) = age {
        return tr!("group-year", year = year.to_string());
    }
    tr!(
        "group-age",
        age = match age {
            Age::Later => "later",
            Age::Today => "today",
            Age::Yesterday => "yesterday",
            Age::EarlierThisWeek => "this-week",
            Age::LastWeek => "last-week",
            Age::EarlierThisMonth => "this-month",
            Age::LastMonth => "last-month",
            Age::EarlierThisYear => "this-year",
            Age::LongAgo | Age::Year(_) => "long-ago",
        }
    )
}

/// The header a group with `heading` shows, `members` being its items in order. A song group's
/// tag is the spelling of its members' that comes first in name order, so the sort's direction
/// leaves it alone.
fn title(heading: &Heading, members: &[&Item], field: Field, media: &MediaProbes) -> String {
    let first = members[0];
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
        Heading::Age(a) => age_title(*a),
        Heading::Folder(dir) => crate::place::shown(dir),
        Heading::Song { file: false, .. } => tr!("group-song-folders"),
        Heading::Song {
            by: SongGroup::Unread,
            ..
        } => tr!("group-song-unread"),
        Heading::Song {
            by: SongGroup::Taken(age),
            ..
        } => match age {
            Some(age) => age_title(*age),
            None => tr!("group-picture-none", field = "taken"),
        },
        Heading::Song {
            by: SongGroup::Dimensions(size),
            ..
        } => match size {
            Some((_, w, h)) => crate::mediaprobe::dimensions_text((*w, *h)),
            None => tr!("group-picture-none", field = "dimensions"),
        },
        Heading::Song {
            by: SongGroup::Length(span),
            ..
        } => tr!(
            "group-length",
            span = match span {
                Span::Unknown => "unknown",
                Span::UnderAMinute => "minute",
                Span::UnderFive => "five",
                Span::UnderTen => "ten",
                Span::UnderHalfHour => "half-hour",
                Span::UnderAnHour => "hour",
                Span::Longer => "longer",
            }
        ),
        Heading::Song {
            by: SongGroup::Tag(_),
            ..
        } => match (members.iter())
            .filter_map(|it| song_tag(field, media.of(it)).filter(|t| !t.is_empty()))
            .min_by_key(|t| natural_key(t))
        {
            Some(tag) => tag.to_string(),
            None => tr!(
                "group-song-none",
                field = match field {
                    Field::Artist => "artist",
                    _ => "album",
                }
            ),
        },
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
        .map(|it| heading(it, field, asc, ages, media))
        .collect::<Option<_>>()?;
    let mut order = sort_order(items, field, asc, spaces, media);
    let lead = order.partition_point(|&i| row_rank(&items[i]) != usize::MAX);
    order[lead..].sort_by(|&a, &b| match asc {
        true => heads[a].cmp(&heads[b]),
        false => heads[b].cmp(&heads[a]),
    });
    let starts: Vec<usize> = (lead..order.len())
        .filter(|&k| k == lead || heads[order[k]] != heads[order[k - 1]])
        .collect();
    let ends = starts.iter().skip(1).copied().chain([order.len()]);
    let groups = (starts.iter().zip(ends))
        .map(|(&k, end)| {
            let members: Vec<&Item> = order[k..end].iter().map(|&i| &items[i]).collect();
            (title(&heads[order[k]], &members, field, media), k)
        })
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
            broken_link: false,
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
            changed: None,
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
            (at(12, 17, 23), Age::Today),
            (at(12, 18, 0), Age::Later),
            (Some(locale::mktime(2031, 1, 1, 9, 0, 0)), Age::Later),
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
            (
                Some(locale::mktime(2025, 12, 31, 23, 0, 0)),
                Age::Year(2025),
            ),
            (Some(locale::mktime(1958, 6, 1, 12, 0, 0)), Age::Year(1958)),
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
        assert_eq!(jan2.of(at(2026, 11, 30)), Age::Year(2026));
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
    fn years_before_this_one_head_a_group_each_in_the_sorts_direction() {
        let ages = Ages::at(thursday(), 1);
        let at = |y, mo| Some(locale::mktime(y, mo, 1, 9, 0, 0));
        let items = [
            item("a", false, 1, at(1965, 5), "File"),
            item("b", false, 1, at(2024, 2), "File"),
            item("c", false, 1, at(1965, 9), "File"),
            item("d", false, 1, at(2026, 3), "File"),
            item("e", false, 1, None, "File"),
        ];
        let by = |asc| {
            let (spaces, media) = (Spaces::default(), MediaProbes::default());
            grouped(&items, Field::Modified, asc, &spaces, &media, &ages).unwrap()
        };
        let (order, groups) = by(false);
        assert_eq!(order, [3, 1, 2, 0, 4]);
        assert_eq!(
            titles(&groups),
            ["Earlier this year", "2024", "1965", "A long time ago"]
        );
        assert_eq!(
            titles(&by(true).1),
            ["A long time ago", "1965", "2024", "Earlier this year"]
        );
    }

    /// `names` as sound files, with `tags` read for those it names.
    fn songs(names: &[&str], tags: &[(&str, reprisefs::media::Media)]) -> (Vec<Item>, MediaProbes) {
        let mut items: Vec<Item> = (names.iter())
            .map(|n| item(n, false, 1, None, "MP3 audio"))
            .collect();
        items.push(item("Live", true, 0, None, "File Folder"));
        let mut media = MediaProbes::default();
        for it in &mut items {
            it.mime = (!it.is_dir).then(|| "audio/mpeg".into());
            if let Some((_, m)) = tags.iter().find(|(n, _)| *n == it.name) {
                media.put(it, m.clone());
            }
        }
        (items, media)
    }

    fn by_artist(artist: &str) -> reprisefs::media::Media {
        reprisefs::media::Media {
            artist: Some(artist.into()),
            ..Default::default()
        }
    }

    #[test]
    fn an_artist_sort_heads_each_artist_in_one_spelling_either_way_and_the_unread_songs_last() {
        let (items, media) = songs(
            &["a.mp3", "b.mp3", "c.mp3", "d.mp3", "e.mp3"],
            &[
                ("a.mp3", by_artist("Band 10")),
                ("b.mp3", by_artist("Band 2")),
                ("c.mp3", by_artist("band 02")),
                ("d.mp3", reprisefs::media::Media::default()),
            ],
        );
        let ages = Ages::at(thursday(), 1);
        let by_artist = |asc| {
            let spaces = Spaces::default();
            grouped(&items, Field::Artist, asc, &spaces, &media, &ages).unwrap()
        };
        let (order, groups) = by_artist(true);
        let names: Vec<&str> = order.iter().map(|&i| items[i].name.as_str()).collect();
        assert_eq!(names, ["Live", "d.mp3", "b.mp3", "c.mp3", "a.mp3", "e.mp3"]);
        assert_eq!(
            titles(&groups),
            ["Folders", "No artist", "Band 2", "Band 10", "Not read yet"]
        );
        let (_, groups) = by_artist(false);
        assert_eq!(
            titles(&groups),
            ["Band 10", "Band 2", "No artist", "Not read yet", "Folders"]
        );
    }

    #[test]
    fn a_length_sort_heads_spans_at_1_5_10_30_and_60_minutes_then_the_unread_songs() {
        let long = |secs| reprisefs::media::Media {
            length: Some(Duration::from_secs(secs)),
            ..Default::default()
        };
        let lengths = [59, 60, 299, 300, 600, 1800, 3599, 3600];
        let names: Vec<String> = (0..lengths.len()).map(|i| format!("{i}.mp3")).collect();
        let mut tags: Vec<(&str, reprisefs::media::Media)> = (names.iter().zip(lengths))
            .map(|(n, secs)| (n.as_str(), long(secs)))
            .collect();
        tags.push(("none.mp3", reprisefs::media::Media::default()));
        let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
        all.extend(["none.mp3", "unread.mp3"]);
        let (items, media) = songs(&all, &tags);
        let ages = Ages::at(thursday(), 1);
        let (_, groups) = grouped(
            &items,
            Field::Length,
            false,
            &Spaces::default(),
            &media,
            &ages,
        )
        .unwrap();
        assert_eq!(
            groups
                .iter()
                .map(|(t, k)| (t.as_str(), *k))
                .collect::<Vec<_>>(),
            [
                ("Over an hour", 0),
                ("30 to 60 minutes", 1),
                ("10 to 30 minutes", 3),
                ("5 to 10 minutes", 4),
                ("1 to 5 minutes", 5),
                ("Under 1 minute", 7),
                ("Unknown length", 8),
                ("Not read yet", 9),
                ("Folders", 10),
            ]
        );
    }

    #[test]
    fn a_date_taken_sort_heads_the_ages_and_a_dimensions_sort_each_size_by_its_pixels() {
        let picture = |taken, dimensions| reprisefs::media::Media {
            taken,
            dimensions,
            ..Default::default()
        };
        let (mut items, mut media) = songs(&["a", "b", "c", "d", "e"], &[]);
        for it in items.iter_mut().filter(|it| !it.is_dir) {
            it.mime = Some("image/jpeg".into());
        }
        let at = |mo, d| Some(locale::mktime(2026, mo, d, 9, 0, 0));
        media.put(&items[0], picture(at(12, 17), Some((3000, 4000))));
        media.put(&items[1], picture(at(2, 1), Some((640, 480))));
        media.put(&items[2], picture(None, Some((3000, 4000))));
        let taken = Some(locale::mktime(1965, 5, 1, 9, 0, 0));
        media.put(&items[3], picture(taken, None));
        let ages = Ages::at(thursday(), 1);
        let by = |field, asc| {
            grouped(&items, field, asc, &Spaces::default(), &media, &ages)
                .unwrap()
                .1
        };
        assert_eq!(
            titles(&by(Field::Taken, true)),
            [
                "Folders",
                "No date taken",
                "1965",
                "Earlier this year",
                "Today",
                "Not read yet"
            ]
        );
        assert_eq!(
            by(Field::Dimensions, false)
                .iter()
                .map(|(t, k)| (t.as_str(), *k))
                .collect::<Vec<_>>(),
            [
                ("3000 x 4000", 0),
                ("640 x 480", 2),
                ("Unknown dimensions", 3),
                ("Not read yet", 4),
                ("Folders", 5)
            ]
        );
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
