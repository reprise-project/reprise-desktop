use super::*;
use crate::locale::mktime;
use std::sync::atomic::AtomicBool;

/// Wednesday 16 December 2026, 15:00 local, weeks starting on Monday.
fn cal(order: DateOrder) -> Calendar {
    Calendar {
        now: mktime(2026, 12, 16, 15, 0, 0),
        order,
        first_weekday: 1,
    }
}

fn parse(text: &str) -> Terms {
    Terms::parse(text, &cal(DateOrder::Mdy))
}

fn day(y: i32, m: i32, d: i32) -> (i64, i64) {
    (mktime(y, m, d, 0, 0, 0), mktime(y, m, d + 1, 0, 0, 0) - 1)
}

#[test]
fn text_without_terms_is_the_name_as_typed() {
    assert_eq!(parse("  my  report ").name, "my  report");
    assert!(!parse("my report").narrows());
}

#[test]
fn terms_leave_the_other_words_as_the_name() {
    let t = parse("holiday kind:Picture size:>1MB  beach");
    assert_eq!(t.name, "holiday beach");
    assert_eq!(t.kinds, [Kind::Picture]);
    assert_eq!(t.size, Some((MB + 1, u64::MAX)));
    let only = parse("kind:folder");
    assert_eq!((only.name.as_str(), only.narrows()), ("", true));
}

#[test]
fn terms_between_name_words_leave_the_words_to_match_in_any_order() {
    let t = parse("gaard kind:document 2 modified:today");
    assert_eq!(t.name, "gaard 2");
    assert_eq!(t.kinds, [Kind::Document]);
    assert_eq!(t.modified, Some(day(2026, 12, 16)));
    let letter = "Letter to Mrs. Ödegaard number 2.txt";
    assert!(super::super::name_matches(&t.name, letter, false));
}

#[test]
fn an_unknown_key_or_value_stays_in_the_name() {
    let t = parse("kind:banana size:big modified:soon type:pdf");
    assert_eq!(
        t,
        Terms {
            name: "kind:banana size:big modified:soon type:pdf".into(),
            ..Terms::default()
        }
    );
}

#[test]
fn a_key_with_no_value_yet_narrows_by_nothing() {
    let t = parse("beach kind:");
    assert_eq!((t.name.as_str(), t.narrows()), ("beach", false));
    assert_eq!(parse("size:").name, "");
}

#[test]
fn sizes_read_comparisons_and_named_ranges() {
    let s = |v: &str| parse(&format!("size:{v}")).size;
    assert_eq!(s(">100MB"), Some((100 * MB + 1, u64::MAX)));
    assert_eq!(s("<1KB"), Some((0, KB - 1)));
    assert_eq!(s(">=2k"), Some((2 * KB, u64::MAX)));
    assert_eq!(s("<=1.5GB"), Some((0, GB + GB / 2)));
    assert_eq!(s("<=1,5gb"), Some((0, GB + GB / 2)));
    assert_eq!(s(">10"), Some((11, u64::MAX)));
    assert_eq!(s("empty"), Some((0, 0)));
    assert_eq!(s("tiny"), Some((1, 16 * KB)));
    assert_eq!(s("huge"), Some((GB + 1, u64::MAX)));
    assert_eq!(s("<0"), Some((1, 0)), "nothing is under 0 bytes");
    assert_eq!(s(">1XB"), None);
    assert_eq!(s("100MB"), None);
}

#[test]
fn two_sizes_or_two_kinds_must_both_hold() {
    let t = parse("size:>1KB size:<1MB");
    assert_eq!(t.size, Some((KB + 1, MB - 1)));
    let t = parse("kind:picture kind:music");
    assert!(!t.admits(Some(Kind::Picture), false, 0, None));
    assert!(!t.admits(Some(Kind::Music), false, 0, None));
}

#[test]
fn named_periods_end_with_today() {
    let m = |v: &str| parse(&format!("modified:{v}")).modified;
    let end = day(2026, 12, 16).1;
    assert_eq!(m("today"), Some((day(2026, 12, 16).0, end)));
    assert_eq!(m("yesterday"), Some(day(2026, 12, 15)));
    assert_eq!(m("week"), Some((day(2026, 12, 14).0, end)), "Monday");
    assert_eq!(m("month"), Some((day(2026, 12, 1).0, end)));
    assert_eq!(m("year"), Some((day(2026, 1, 1).0, end)));
    let sunday = Calendar {
        first_weekday: 0,
        ..cal(DateOrder::Mdy)
    };
    assert_eq!(
        Terms::parse("modified:week", &sunday).modified,
        Some((day(2026, 12, 13).0, end))
    );
}

#[test]
fn a_date_follows_the_locales_order_and_a_range_spans_both_days() {
    let m = |order, v: &str| Terms::parse(&format!("modified:{v}"), &cal(order)).modified;
    assert_eq!(m(DateOrder::Mdy, "12/3/2026"), Some(day(2026, 12, 3)));
    assert_eq!(m(DateOrder::Dmy, "3.12.2026"), Some(day(2026, 12, 3)));
    assert_eq!(m(DateOrder::Ymd, "2026.12.3"), Some(day(2026, 12, 3)));
    assert_eq!(
        m(DateOrder::Dmy, "2026-12-03"),
        Some(day(2026, 12, 3)),
        "a four-digit first number is the year"
    );
    assert_eq!(
        m(DateOrder::Mdy, "12/10/2026..12/1/2026"),
        Some((day(2026, 12, 1).0, day(2026, 12, 10).1)),
        "the earlier date starts the range"
    );
    assert_eq!(m(DateOrder::Mdy, "2/30/2026"), None);
    assert_eq!(m(DateOrder::Mdy, "13/1/2026"), None);
    assert_eq!(m(DateOrder::Mdy, "12/3"), None);
}

#[test]
fn admits_checks_each_term() {
    let t = parse("kind:document size:<1KB modified:today");
    let noon = mktime(2026, 12, 16, 12, 0, 0);
    assert!(t.admits(Some(Kind::Document), false, 10, Some(noon)));
    assert!(!t.admits(Some(Kind::Picture), false, 10, Some(noon)));
    assert!(!t.admits(Some(Kind::Document), false, 2000, Some(noon)));
    assert!(!t.admits(Some(Kind::Document), false, 10, Some(noon - 86_400)));
    assert!(!t.admits(Some(Kind::Document), false, 10, None));
    assert!(
        !parse("size:<1KB").admits(Some(Kind::Folder), true, 0, None),
        "a folder has no size"
    );
}

#[test]
fn a_kind_comes_from_the_folder_the_program_or_the_type() {
    let tree = MimeTree::default().with_generic_icons([
        "application/zip:package-x-generic\napplication/vnd.rar:package-x-generic\n\
         application/x-compressed-tar:package-x-generic\n\
         application/epub+zip:x-office-document\napplication/x-font-bdf:font-x-generic\n\
         application/vnd.oasis.opendocument.spreadsheet:x-office-spreadsheet\n\
         image/x-photo-cd:media-optical\nmessage/rfc822:emblem-mail\n",
    ]);
    assert_eq!(
        Kind::of(true, false, Some("image/png"), &tree),
        Some(Kind::Folder)
    );
    assert_eq!(
        Kind::of(false, true, Some("text/x-shellscript"), &tree),
        Some(Kind::Program)
    );
    let of = |m| Kind::of(false, false, Some(m), &tree);
    assert_eq!(of("image/jpeg"), Some(Kind::Picture));
    assert_eq!(of("audio/flac"), Some(Kind::Music));
    assert_eq!(of("video/mp4"), Some(Kind::Video));
    assert_eq!(of("application/zip"), Some(Kind::Archive));
    assert_eq!(of("application/x-compressed-tar"), Some(Kind::Archive));
    assert_eq!(of("application/vnd.rar"), Some(Kind::Archive));
    assert_eq!(of("application/epub+zip"), Some(Kind::Document));
    assert_eq!(
        of("application/vnd.oasis.opendocument.spreadsheet"),
        Some(Kind::Document)
    );
    assert_eq!(of("application/pdf"), Some(Kind::Document));
    assert_eq!(of("font/ttf"), None);
    assert_eq!(of("application/x-font-bdf"), None);
    assert_eq!(of("image/x-photo-cd"), Some(Kind::Picture));
    assert_eq!(of("message/rfc822"), Some(Kind::Document));
    assert_eq!(Kind::of(false, false, None, &tree), Some(Kind::Document));
}

#[test]
fn a_kind_filter_keeps_only_hits_of_that_kind() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (pic, doc, sub) = (
        dir.path().join("a.png"),
        dir.path().join("a.txt"),
        dir.path().join("a-dir"),
    );
    std::fs::write(&pic, "x").expect("write");
    std::fs::write(&doc, "x").expect("write");
    std::fs::create_dir(&sub).expect("mkdir");
    let globs = Arc::new(MimeDb::parse(["50:image/png:*.png\n50:text/plain:*.txt\n"]));
    let found = |text: &str| {
        let mut q = super::super::Query::folder("", dir.path());
        Terms::parse(text, &cal(DateOrder::Mdy)).narrow(&mut q.filter, &globs);
        let lines: Vec<String> = [&pic, &doc, &sub]
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        let mut cmd = std::process::Command::new("printf");
        cmd.arg("%s\\0").args(lines);
        super::super::collect(cmd, &q, &AtomicBool::new(false))
    };
    assert_eq!(found("kind:picture"), [pic.as_path()]);
    assert_eq!(found("kind:document"), [doc.as_path()]);
    assert_eq!(found("kind:folder"), [sub.as_path()]);
}
