//! Renaming several items at once: the new names a find and replace, a numbered base name or the
//! photos' dates give, which of them cannot be taken, and the order of renames that applies them.

use crate::orient::Taken;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scheme {
    /// Every match of `find` becomes `with`; an empty `find` changes nothing.
    Replace {
        find: String,
        with: String,
        ignore_case: bool,
    },
    /// `base (1)`, `base (2)`... in the order given.
    Number { base: String },
    /// The date each item was taken ([`crate::bydate::stem`]), in the items' order. An item without
    /// one keeps its name.
    Taken(Vec<Option<Taken>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub scheme: Scheme,
    /// The extension stays as it was and the scheme works on the rest of the name.
    pub keep_ext: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Holding `/` or NUL, the characters no name can have.
    Character(char),
    /// Empty, `.` or `..`, or over 255 bytes.
    Invalid,
    /// Another item keeps this name, or another new name is the same.
    Taken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
}

impl Row {
    pub fn changes(&self) -> bool {
        self.old != self.new
    }
}

/// The rows for `items` (path and whether it is a folder) in the order given. `others` are the
/// paths listed beside them that are not being renamed. A name is taken only by another in the
/// same folder.
pub fn plan(items: &[(&Path, bool)], others: &[&Path], opts: &Options) -> Vec<Row> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let olds: Vec<String> = (items.iter())
        .map(|&(path, _)| name(path).unwrap_or_default())
        .collect();
    // A date says nothing of a file's type.
    let keep_ext = opts.keep_ext || matches!(opts.scheme, Scheme::Taken(_));
    let split: Vec<(&str, &str)> = (olds.iter().zip(items))
        .map(|(old, &(_, is_dir))| match keep_ext && !is_dir {
            true => split_ext(old),
            false => (old.as_str(), ""),
        })
        .collect();
    let folders: Vec<Option<&Path>> = items.iter().map(|(p, _)| p.parent()).collect();
    let dated = match &opts.scheme {
        Scheme::Taken(taken) => dated(&folders, &split, taken, others),
        _ => Vec::new(),
    };
    let mut rows: Vec<Row> = (split.iter().zip(&olds).enumerate())
        .map(|(i, (&(stem, ext), old))| {
            let stem = match &opts.scheme {
                Scheme::Replace {
                    find,
                    with,
                    ignore_case,
                } => replace_all(stem, find, with, *ignore_case),
                Scheme::Number { base } => format!("{base} ({})", i + 1),
                Scheme::Taken(_) => dated[i].clone(),
            };
            Row {
                new: stem + ext,
                old: old.clone(),
                problem: None,
            }
        })
        .collect();
    let mut given: HashMap<(Option<&Path>, &str), usize> = HashMap::new();
    for (&f, r) in folders.iter().zip(&rows) {
        *given.entry((f, &r.new)).or_default() += 1;
    }
    let kept: HashSet<(Option<&Path>, Cow<str>)> = (folders.iter().zip(&rows))
        .filter(|(_, r)| !r.changes())
        .map(|(&f, r)| (f, Cow::Borrowed(r.old.as_str())))
        .chain(
            others
                .iter()
                .filter_map(|p| Some((p.parent(), p.file_name()?.to_string_lossy()))),
        )
        .collect();
    let problems: Vec<Option<Problem>> = (folders.iter().zip(&rows))
        .map(|(&f, r)| {
            if !r.changes() {
                None
            } else if let Some(bad) = r.new.chars().find(|c| matches!(c, '/' | '\0')) {
                Some(Problem::Character(bad))
            } else if !valid(&r.new) {
                Some(Problem::Invalid)
            } else if kept.contains(&(f, Cow::Borrowed(r.new.as_str())))
                || given[&(f, r.new.as_str())] > 1
            {
                Some(Problem::Taken)
            } else {
                None
            }
        })
        .collect();
    for (r, p) in rows.iter_mut().zip(problems) {
        r.problem = p;
    }
    rows
}

/// The stem each item gets for its date in `taken`; `split` is each one's stem and extension. Equal
/// dates count from ` (2)` past every name in use, in any case of its letters, as some drives take
/// `a.JPG` and `a.jpg` for one. An item that has a name of its date already keeps it, so a second
/// rename changes nothing.
fn dated(
    folders: &[Option<&Path>],
    split: &[(&str, &str)],
    taken: &[Option<Taken>],
    others: &[&Path],
) -> Vec<String> {
    let want: Vec<Option<String>> = (0..split.len())
        .map(|i| taken.get(i).copied().flatten().map(crate::bydate::stem))
        .collect();
    let named = |stem: &str, date: &str| {
        stem.strip_prefix(date)
            .is_some_and(|n| n.is_empty() || crate::names::is_paren(n))
    };
    let kept: Vec<bool> = (split.iter().zip(&want))
        .map(|((stem, _), want)| want.as_ref().is_none_or(|w| named(stem, w)))
        .collect();
    let full = |stem: &str, ext: &str| (stem.to_owned() + ext).to_lowercase();
    let mut used: HashSet<(Option<&Path>, String)> = (others.iter())
        .filter_map(|p| Some((p.parent(), p.file_name()?.to_string_lossy().to_lowercase())))
        .collect();
    for i in (0..split.len()).filter(|&i| kept[i]) {
        used.insert((folders[i], full(split[i].0, split[i].1)));
    }
    let mut next: HashMap<(Option<&Path>, String), u64> = HashMap::new();
    (want.into_iter().enumerate())
        .map(|(i, want)| {
            let (stem, ext) = split[i];
            let Some(want) = want.filter(|_| !kept[i]) else {
                return stem.to_owned();
            };
            let n = next.entry((folders[i], full(&want, ext))).or_insert(1);
            loop {
                let stem = match *n {
                    1 => want.clone(),
                    n => want.clone() + &crate::names::paren(n),
                };
                *n += 1;
                if used.insert((folders[i], full(&stem, ext))) {
                    return stem;
                }
            }
        })
        .collect()
}

/// Whether `rows` can be applied: no problem, and at least one name changes.
pub fn ready(rows: &[Row]) -> bool {
    rows.iter().all(|r| r.problem.is_none()) && rows.iter().any(Row::changes)
}

/// The renames that apply `rows` to `paths` (parallel to them), in order. When a new name is
/// another item's old one, every item first moves to a temporary name holding `tag`, so no rename
/// lands on a name still in use.
pub fn steps(paths: &[PathBuf], rows: &[Row], tag: &str) -> Vec<(PathBuf, PathBuf)> {
    let moves: Vec<(&PathBuf, &Row)> = paths
        .iter()
        .zip(rows)
        .filter(|(_, r)| r.changes())
        .collect();
    let target = |p: &Path, name: &str| p.with_file_name(name);
    let olds: HashSet<&str> = moves.iter().map(|(_, r)| r.old.as_str()).collect();
    let crossed = moves.iter().any(|(_, r)| olds.contains(r.new.as_str()));
    if !crossed {
        return moves
            .iter()
            .map(|(p, r)| ((*p).clone(), target(p, &r.new)))
            .collect();
    }
    let temps: Vec<PathBuf> = moves
        .iter()
        .enumerate()
        .map(|(i, (p, _))| target(p, &format!(".{tag}-{i}")))
        .collect();
    let first = moves
        .iter()
        .zip(&temps)
        .map(|((p, _), t)| ((*p).clone(), t.clone()));
    let then = moves
        .iter()
        .zip(&temps)
        .map(|((p, r), t)| (t.clone(), target(p, &r.new)));
    first.chain(then).collect()
}

/// A rename of [`apply`] that failed: its source, the error, and the renames before it that
/// could not be reversed, for the undo stack.
#[derive(Debug)]
pub struct Failed {
    pub from: PathBuf,
    pub error: std::io::Error,
    pub left: Vec<(PathBuf, PathBuf)>,
}

/// Runs `steps` in order, none of them replacing a file. On a failure the renames already done
/// are reversed, last first.
pub fn apply(steps: &[(PathBuf, PathBuf)]) -> Result<(), Failed> {
    for (i, (from, to)) in steps.iter().enumerate() {
        if let Err(error) = crate::hidden::rename(from, to) {
            let mut left = steps[..i].to_vec();
            while let Some((a, b)) = left.last() {
                if let Err(e) = crate::hidden::rename(b, a) {
                    log::warn!("reprisefs: could not rename {} back: {e}", b.display());
                    break;
                }
                left.pop();
            }
            return Err(Failed {
                from: from.clone(),
                error,
                left,
            });
        }
    }
    Ok(())
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && name.len() <= 255
}

/// The stem and extension as [`crate::names::numbered`] splits them.
fn split_ext(name: &str) -> (&str, &str) {
    name.split_at(crate::names::ext_at(name.as_bytes()))
}

fn replace_all(hay: &str, find: &str, with: &str, ignore_case: bool) -> String {
    if find.is_empty() {
        return hay.to_string();
    }
    if !ignore_case {
        return hay.replace(find, with);
    }
    let needle: Vec<char> = find.chars().flat_map(char::to_lowercase).collect();
    let mut out = String::with_capacity(hay.len());
    let mut rest = hay;
    while let Some(c) = rest.chars().next() {
        match folded_prefix(rest, &needle) {
            Some(len) => {
                out.push_str(with);
                rest = &rest[len..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// The byte length of the start of `s` whose lowercase is `needle`.
fn folded_prefix(s: &str, needle: &[char]) -> Option<usize> {
    let mut want = needle.iter();
    let mut len = 0;
    for c in s.chars() {
        for l in c.to_lowercase() {
            if want.next() != Some(&l) {
                return None;
            }
        }
        len += c.len_utf8();
        if want.len() == 0 {
            return Some(len);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(find: &str, with: &str, ignore_case: bool, keep_ext: bool) -> Options {
        Options {
            scheme: Scheme::Replace {
                find: find.into(),
                with: with.into(),
                ignore_case,
            },
            keep_ext,
        }
    }

    fn number(base: &str, keep_ext: bool) -> Options {
        Options {
            scheme: Scheme::Number { base: base.into() },
            keep_ext,
        }
    }

    fn taken(times: &[Option<(i32, i32)>], keep_ext: bool) -> Options {
        let of = |(hour, minute)| Taken {
            year: 2024,
            month: 7,
            day: 5,
            hour,
            minute,
            second: 0,
        };
        Options {
            scheme: Scheme::Taken(times.iter().map(|t| t.map(of)).collect()),
            keep_ext,
        }
    }

    fn at<'a>(items: &[(&'a str, bool)]) -> Vec<(&'a Path, bool)> {
        items.iter().map(|&(n, d)| (Path::new(n), d)).collect()
    }

    fn news(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.new.as_str()).collect()
    }

    #[test]
    fn numbering_follows_the_order_given_and_keeps_extensions() {
        let items = [("b.jpg", false), ("a.png", false), ("Notes", true)];
        let rows = plan(&at(&items), &[], &number("Photo", true));
        assert_eq!(news(&rows), ["Photo (1).jpg", "Photo (2).png", "Photo (3)"]);
        assert!(ready(&rows));
        let rows = plan(&at(&items), &[], &number("Photo", false));
        assert_eq!(news(&rows), ["Photo (1)", "Photo (2)", "Photo (3)"]);
    }

    #[test]
    fn dates_name_photos_equal_ones_count_past_names_in_use_and_undated_ones_keep_theirs() {
        let items = [
            ("/p/a.jpg", false),
            ("/p/b.JPG", false),
            ("/p/c.jpg", false),
            ("/p/a.png", false),
            ("/p/notes.txt", false),
            ("/q/d.jpg", false),
            ("/p/e.jpg", false),
        ];
        let eight = Some((8, 5));
        let times = [eight, eight, eight, eight, None, eight, Some((20, 0))];
        let others = [Path::new("/p/2024-07-05 08.05.00 (2).jpg")];
        let rows = plan(&at(&items), &others, &taken(&times, true));
        let unticked = plan(&at(&items), &others, &taken(&times, false));
        assert_eq!(rows, unticked, "a date always keeps the extension");
        assert_eq!(
            news(&rows),
            [
                "2024-07-05 08.05.00.jpg",
                "2024-07-05 08.05.00 (3).JPG",
                "2024-07-05 08.05.00 (4).jpg",
                "2024-07-05 08.05.00.png",
                "notes.txt",
                "2024-07-05 08.05.00.jpg",
                "2024-07-05 20.00.00.jpg",
            ]
        );
        assert!(ready(&rows));
    }

    #[test]
    fn a_second_rename_by_date_changes_nothing() {
        let items = [
            ("2024-07-05 08.05.00 (2).jpg", false),
            ("2024-07-05 08.05.00.jpg", false),
            ("2024-07-05 08.05.00 (x).jpg", false),
        ];
        let rows = plan(&at(&items), &[], &taken(&[Some((8, 5)); 3], true));
        let changed: Vec<_> = rows.iter().filter(|r| r.changes()).collect();
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(changed[0].new, "2024-07-05 08.05.00 (3).jpg");
        assert!(!ready(&rows[..2]));
    }

    #[test]
    fn numbering_a_compressed_tar_keeps_both_parts_of_its_extension() {
        let items = [("s1.tar.gz", false), ("mods.tar.xz", false)];
        let rows = plan(&at(&items), &[], &number("Game file", true));
        assert_eq!(rows[0].new, "Game file (1).tar.gz");
        assert_eq!(rows[1].new, "Game file (2).tar.xz");
    }

    #[test]
    fn a_folder_keeps_its_dots_and_a_dot_file_has_no_extension() {
        let items = [("v1.2", true), (".bashrc", false), ("Mr. Smith", false)];
        let rows = plan(&at(&items), &[], &replace(".", "_", false, true));
        assert_eq!(news(&rows), ["v1_2", "_bashrc", "Mr_ Smith"]);
    }

    #[test]
    fn find_and_replace_works_on_the_stem_unless_extensions_are_off() {
        let items = [("draft.txt", false), ("txt notes.txt", false)];
        let rows = plan(&at(&items), &[], &replace("txt", "md", false, true));
        assert_eq!(news(&rows), ["draft.txt", "md notes.txt"]);
        let rows = plan(&at(&items), &[], &replace("txt", "md", false, false));
        assert_eq!(news(&rows), ["draft.md", "md notes.md"]);
    }

    #[test]
    fn ignoring_case_matches_any_case_and_keeps_the_rest() {
        let items = [
            ("IMG_001.JPG", false),
            ("img_002.jpg", false),
            ("Straße img", false),
        ];
        let rows = plan(&at(&items), &[], &replace("img_", "Holiday ", true, true));
        assert_eq!(
            news(&rows),
            ["Holiday 001.JPG", "Holiday 002.jpg", "Straße img"]
        );
        let rows = plan(&at(&items), &[], &replace("img_", "Holiday ", false, true));
        assert_eq!(
            news(&rows),
            ["IMG_001.JPG", "Holiday 002.jpg", "Straße img"]
        );
        let rows = plan(
            &at(&[("STRASSE", false)]),
            &[],
            &replace("straße", "x", true, true),
        );
        assert_eq!(
            news(&rows),
            ["STRASSE"],
            "no match across a folded expansion"
        );
    }

    #[test]
    fn an_empty_find_changes_nothing_and_is_not_ready() {
        let rows = plan(
            &at(&[("a", false), ("b", false)]),
            &[],
            &replace("", "x", false, true),
        );
        assert_eq!(news(&rows), ["a", "b"]);
        assert!(rows.iter().all(|r| r.problem.is_none()));
        assert!(!ready(&rows), "nothing to rename");
    }

    #[test]
    fn a_name_kept_elsewhere_or_given_twice_is_taken() {
        let others = [Path::new("Photo (2).jpg")];
        let items = [("a.jpg", false), ("b.jpg", false)];
        let rows = plan(&at(&items), &others, &number("Photo", true));
        assert_eq!(rows[0].problem, None);
        assert_eq!(rows[1].problem, Some(Problem::Taken));
        assert!(!ready(&rows));

        let items = [("a1.txt", false), ("a2.txt", false), ("a", false)];
        let rows = plan(&at(&items), &[], &replace("1", "2", false, true));
        assert_eq!(rows[0].problem, Some(Problem::Taken), "a2.txt stays");
        assert_eq!(rows[1].problem, None, "unchanged");
        let rows = plan(&at(&items), &[], &replace("a", "", false, false));
        assert_eq!(news(&rows), ["1.txt", "2.txt", ""]);
        assert_eq!(rows[2].problem, Some(Problem::Invalid));

        let items = [("x.a", false), ("x.b", false)];
        let rows = plan(&at(&items), &[], &replace("x", "y", false, false));
        assert!(ready(&rows));
        let rows = plan(&at(&items), &[], &replace(".a", ".b", false, false));
        assert_eq!(rows[0].problem, Some(Problem::Taken), "x.b keeps its name");
    }

    #[test]
    fn a_name_is_taken_only_within_its_own_folder() {
        let items = [
            (Path::new("/a/x.txt"), false),
            (Path::new("/b/x.txt"), false),
        ];
        let others = [Path::new("/c/y.txt")];
        let rows = plan(&items, &others, &replace("x", "y", false, true));
        assert!(ready(&rows), "y.txt is free in /a and /b");
        let others = [Path::new("/b/y.txt")];
        let rows = plan(&items, &others, &replace("x", "y", false, true));
        assert_eq!(rows[0].problem, None);
        assert_eq!(rows[1].problem, Some(Problem::Taken), "/b keeps a y.txt");
    }

    #[test]
    fn slashes_dots_and_long_names_are_not_valid() {
        let items = [("a", false), ("b", false), ("c", false)];
        for (with, problem) in [
            ("x/y", Problem::Character('/')),
            (".", Problem::Invalid),
            ("..", Problem::Invalid),
            (&"n".repeat(256), Problem::Invalid),
        ] {
            let rows = plan(&at(&items[..1]), &[], &replace("a", with, false, true));
            assert_eq!(rows[0].problem, Some(problem), "{with:?}");
        }
        let rows = plan(&at(&items), &[], &replace("b", "\0", false, true));
        assert_eq!(rows[1].problem, Some(Problem::Character('\0')));
    }

    #[test]
    fn names_taken_by_each_other_go_through_temporary_names() {
        let dir = PathBuf::from("/home/u/Pictures");
        let paths = vec![dir.join("a"), dir.join("b"), dir.join("c")];
        let items = [("a", false), ("b", false), ("c", false)];
        let rows = plan(&at(&items), &[], &number("x", true));
        assert_eq!(
            steps(&paths, &rows, "t"),
            vec![
                (dir.join("a"), dir.join("x (1)")),
                (dir.join("b"), dir.join("x (2)")),
                (dir.join("c"), dir.join("x (3)")),
            ]
        );
        let rows = plan(&at(&items[..2]), &[], &replace("", "", false, true));
        assert!(steps(&paths[..2], &rows, "t").is_empty());
        let rows = vec![
            Row {
                old: "a".into(),
                new: "b".into(),
                problem: None,
            },
            Row {
                old: "b".into(),
                new: "a".into(),
                problem: None,
            },
        ];
        assert_eq!(
            steps(&paths[..2], &rows, "t"),
            vec![
                (dir.join("a"), dir.join(".t-0")),
                (dir.join("b"), dir.join(".t-1")),
                (dir.join(".t-0"), dir.join("b")),
                (dir.join(".t-1"), dir.join("a")),
            ]
        );
    }

    #[test]
    fn apply_swaps_names_and_a_failure_puts_every_name_back() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let d = dir.path();
        std::fs::write(d.join("a"), "A").expect("write");
        std::fs::write(d.join("b"), "B").expect("write");
        let paths = vec![d.join("a"), d.join("b")];
        let rows = vec![
            Row {
                old: "a".into(),
                new: "b".into(),
                problem: None,
            },
            Row {
                old: "b".into(),
                new: "a".into(),
                problem: None,
            },
        ];
        apply(&steps(&paths, &rows, "t")).expect("the swap applies");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(d.join("b")).unwrap(), "A");

        std::fs::write(d.join("c"), "C").expect("write");
        let s = vec![(d.join("a"), d.join("x")), (d.join("b"), d.join("c"))];
        let failed = apply(&s).expect_err("c is taken");
        assert_eq!(failed.from, d.join("b"));
        assert!(failed.left.is_empty(), "the first rename was reversed");
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "B");
        assert!(!d.join("x").exists());
    }

    #[test]
    fn a_rotation_among_the_items_is_not_a_clash() {
        let items = [("Photo (1)", false), ("Photo (2)", false)];
        let rows = plan(&at(&items), &[], &replace("Photo", "Photo", false, true));
        assert!(!ready(&rows), "nothing changes");
        let items = [("Photo (2)", false), ("Photo (1)", false)];
        let rows = plan(&at(&items), &[], &number("Photo", true));
        assert_eq!(news(&rows), ["Photo (1)", "Photo (2)"]);
        assert!(ready(&rows), "each name is freed by the other's rename");
    }

    /// The problems of `rows` checked pair by pair: a changed, valid name is taken when an item
    /// kept in the same folder has it or another row in that folder is given it too.
    fn pairwise(items: &[(&Path, bool)], others: &[&Path], rows: &[Row]) -> Vec<Option<Problem>> {
        let folder = |p: &Path| p.parent().map(Path::to_path_buf);
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let kept: Vec<(Option<PathBuf>, String)> = (items.iter().zip(rows))
            .filter(|(_, r)| !r.changes())
            .map(|((p, _), r)| (folder(p), r.old.clone()))
            .chain(others.iter().filter_map(|p| Some((folder(p), name(p)?))))
            .collect();
        (items.iter().zip(rows))
            .map(|((p, _), r)| {
                let f = folder(p);
                let given = (items.iter().zip(rows))
                    .filter(|((q, _), o)| folder(q) == f && o.new == r.new)
                    .count();
                if !r.changes() {
                    None
                } else if r.new.contains('/') {
                    Some(Problem::Character('/'))
                } else if !valid(&r.new) {
                    Some(Problem::Invalid)
                } else if kept.contains(&(f, r.new.clone())) || given > 1 {
                    Some(Problem::Taken)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn problems_follow_the_pairwise_rule_across_folders() {
        let items: Vec<(PathBuf, bool)> = (0..60)
            .map(|i| {
                let dir = ["/a", "/b", "/a/c"][i % 3];
                let name = match i % 5 {
                    0 => format!("x{}.txt", i % 4),
                    1 => format!("y{}.txt", i % 7),
                    2 => format!("y{i}"),
                    3 => format!("x{i}.txt"),
                    _ => "keep".to_string(),
                };
                (Path::new(dir).join(name), i % 11 == 0)
            })
            .collect();
        let items: Vec<(&Path, bool)> = items.iter().map(|(p, d)| (p.as_path(), *d)).collect();
        let others = [
            Path::new("/a/y1.txt"),
            Path::new("/b/y3.txt"),
            Path::new("/a/c/y0.txt"),
            Path::new("/d/y2.txt"),
            Path::new("/b/y (7).txt"),
        ];
        let mut seen = Vec::new();
        for opts in [
            replace("x", "y", false, true),
            replace("X", "y", true, false),
            replace("x", "", false, true),
            replace("txt", "/", false, false),
            replace("keep", "", false, false),
            number("y", true),
        ] {
            let rows = plan(&items, &others, &opts);
            let found: Vec<_> = rows.iter().map(|r| r.problem).collect();
            assert_eq!(found, pairwise(&items, &others, &rows), "{opts:?}");
            seen.extend(found);
        }
        for p in [
            None,
            Some(Problem::Taken),
            Some(Problem::Invalid),
            Some(Problem::Character('/')),
        ] {
            assert!(seen.contains(&p), "the sample gives {p:?}");
        }
    }

    #[test]
    fn planning_twenty_thousand_items_finishes_in_seconds() {
        let paths: Vec<PathBuf> = (0..40_000)
            .map(|i| PathBuf::from(format!("/home/u/Pictures/photo {i}.jpg")))
            .collect();
        let (picked, rest) = paths.split_at(20_000);
        let items: Vec<(&Path, bool)> = picked.iter().map(|p| (p.as_path(), false)).collect();
        let others: Vec<&Path> = rest.iter().map(PathBuf::as_path).collect();
        let start = std::time::Instant::now();
        for opts in [
            number("holiday", true),
            replace("photo", "image", false, true),
        ] {
            let rows = plan(&items, &others, &opts);
            assert!(ready(&rows), "{opts:?}");
            assert_eq!(steps(picked, &rows, "t").len(), 20_000);
        }
        let took = start.elapsed();
        assert!(
            took < std::time::Duration::from_secs(10),
            "two plans and steps of 20,000 items beside 20,000 others take under 10 s, took {took:?}"
        );
    }
}
