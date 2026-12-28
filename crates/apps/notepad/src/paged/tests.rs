use super::walk::{Outcome, Task, Walk, ended_as, may_hold};
use super::*;
use crate::menu::{row, title};
use crate::tests::test_ctx;
use crate::{Ask, Notepad};
use repriseapp::{App, Event, Extended, KeyInput, MAIN};
use reprisekit::controls::finddlg;
use reprisekit::controls::form;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::multiedit::{self, FindOpts};
use reprisekit::raster::Canvas;
use reprisekit::textedit::{EditKey, keysym};

/// "line 000" to "line {n-1}".
fn numbered(n: usize) -> String {
    (0..n).map(|i| format!("line {i:03}\n")).collect()
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write");
    path
}

fn texts(p: &mut Paged) -> Vec<String> {
    (0..p.count()).map(|k| p.read(k).expect("read").text).collect()
}

#[test]
fn pages_end_on_a_line_break_and_count_the_lines_before_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = numbered(60);
    let path = file(tmp.path(), "a.log", text.as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    assert_eq!(p.count(), 9, "540 bytes in pages of 64, the last cut short");
    let pages = texts(&mut p);
    assert_eq!(pages.join("\n"), text);
    let mut before = 0;
    for (k, page) in pages.iter().enumerate() {
        assert!(page.starts_with("line "), "page {k} starts a line: {page:?}");
        assert_eq!(p.first_line(k).map(|(l, _)| l), Some(before), "page {k}");
        before += page.lines().count() as u64;
    }
    assert_eq!(before, 60);
}

#[test]
fn a_line_longer_than_a_page_is_cut_on_a_character() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = "\u{e9}\u{20AC}x".repeat(40);
    let path = file(tmp.path(), "one.txt", text.as_bytes());
    let mut p = Paged::open(&path, None, 16).expect("open");
    let pages = texts(&mut p);
    assert_eq!(pages.concat(), text);
    assert!(pages.iter().all(|t| t.len() <= 32), "a page holds at most two pages' bytes");
    assert_eq!(p.first_line(p.count() - 1).map(|(l, _)| l), Some(0));
}

#[test]
fn a_utf16_file_pages_by_its_own_line_breaks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = numbered(20).replace('\n', "\r\n");
    let mut bytes = b"\xFF\xFE".to_vec();
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let path = file(tmp.path(), "wide.txt", &bytes);
    let mut p = Paged::open(&path, None, 64).expect("open");
    assert_eq!(p.format().encoding, Encoding::Utf16Le);
    assert!(p.count() > 1);
    assert_eq!(texts(&mut p).join("\r\n"), text);
}

/// [`Paged::locate`], counting pages until it answers.
fn locate(p: &mut Paged, line: u64) -> io::Result<Option<(usize, usize)>> {
    loop {
        match p.locate(line)? {
            Some(at) => return Ok(at),
            None => p.count_next()?,
        }
    }
}

#[test]
fn locate_finds_the_page_holding_a_line_and_refuses_one_past_the_last() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    for line in [0, 7, 8, 31, 59] {
        let (k, at) = locate(&mut p, line).expect("read").expect("a line");
        let text = p.read(k).expect("read").text;
        assert_eq!(text.lines().nth(at), Some(format!("line {line:03}").as_str()));
    }
    assert!(locate(&mut p, 60).expect("read").is_some(), "the empty line after the last break");
    assert_eq!(locate(&mut p, 61).expect("read"), None);
}

#[test]
fn locate_puts_a_line_longer_than_a_page_on_the_page_it_starts_on() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = format!("short\n{}\nend\n", "x".repeat(100));
    let path = file(tmp.path(), "long.txt", text.as_bytes());
    let mut p = Paged::open(&path, None, 16).expect("open");
    let (k, at) = locate(&mut p, 1).expect("read").expect("a line");
    assert_eq!((k, at), (0, 1), "the long line starts on the first page");
    assert!(p.read(k).expect("read").text.ends_with("\nxxxxxxxxxx"));
    let (k, at) = locate(&mut p, 2).expect("read").expect("a line");
    assert_eq!(p.read(k).expect("read").text.lines().nth(at), Some("end"));
}

#[test]
fn a_file_that_shrinks_reads_short_and_is_noted_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    assert_eq!(p.changed(), None);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_len(100))
        .expect("truncate");
    assert_eq!(p.changed(), Some(Change::Other));
    assert_eq!(p.changed(), None);
    let last = p.count() - 1;
    assert_eq!(p.read(last).expect("read").text, "", "past the end reads nothing");
    assert!(locate(&mut p, 59).is_ok(), "a count past the end never fails");
}

#[test]
fn a_file_replaced_under_the_view_is_noted_and_its_old_text_still_reads() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    let new = file(tmp.path(), "new.log", b"other\n");
    std::fs::rename(&new, &path).expect("replace");
    assert_eq!(p.changed(), Some(Change::Other));
    assert!(p.read(1).expect("read").text.starts_with("line 0"));
}

/// The fds of this process open on `path`.
fn held(path: &Path) -> usize {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let fds = std::fs::read_dir("/proc/self/fd").expect("fds");
    fds.filter_map(|e| std::fs::read_link(e.ok()?.path()).ok()).filter(|to| *to == path).count()
}

#[test]
fn the_view_holds_one_fd_until_another_document_takes_its_place() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut np = Notepad::new(None);
    np.open_paged_with(&path, None, 64);
    for k in 0..np.paged.as_ref().expect("paged").count() {
        np.turn_to(k, At::Top);
    }
    assert_eq!(held(&path), 1);
    np.show_document("", Format::default(), None, None);
    assert_eq!(held(&path), 0);
}

#[test]
fn an_append_is_noted_as_growth() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    append(&path, b"grown\n");
    assert_eq!(p.changed(), Some(Change::Grown));
}

fn append(path: &Path, bytes: &[u8]) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, bytes))
        .expect("append");
}

#[test]
fn a_copy_walk_writes_the_bytes_up_to_the_size_at_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = numbered(60);
    let path = file(tmp.path(), "a.log", text.as_bytes());
    let p = Paged::open(&path, None, 64).expect("open");
    append(&path, b"grown\n");
    let copy = tmp.path().join("copy.log");
    let mut walk = Walk::start(&p, Task::Copy(copy.clone(), None), || {}).expect("start");
    let Outcome::Copied(opened) = walk.wait().1 else {
        panic!("the copy walk copies");
    };
    let (copy_view, stamp) = (*opened).expect("the copy opens");
    assert!(copy_view.is(&copy) && stamp.is_some());
    assert_eq!(std::fs::read(&copy).expect("read"), text.as_bytes());
    assert!(p.is(&path) && !p.is(&copy));
}

#[test]
fn a_count_cancelled_before_it_runs_counts_nothing_more() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let p = Paged::open(&path, None, 16).expect("open");
    let (go, gate) = std::sync::mpsc::channel();
    let mut walk = Walk::gated(&p, Task::Turn(p.count() - 1), gate, || {}).expect("start");
    walk.cancel();
    go.send(()).expect("the walk waits");
    let (counted, outcome) = walk.wait();
    assert!(matches!(outcome, Outcome::Cancelled));
    assert!(counted.expect("the view").counted() < p.count());
}

#[test]
fn a_cancelled_walk_ends_cancelled_unless_its_copy_finished() {
    assert!(matches!(
        ended_as(Ok(Outcome::Copied(Box::new(Err(io::ErrorKind::NotFound.into())))), true),
        Outcome::Copied(_)
    ));
    assert!(matches!(ended_as(Ok(Outcome::Located(Some((1, 2)))), true), Outcome::Cancelled));
    assert!(matches!(ended_as(Ok(Outcome::Located(None)), false), Outcome::Located(None)));
    let stopped = io::Error::from(io::ErrorKind::Interrupted);
    assert!(matches!(ended_as(Err(stopped), true), Outcome::Cancelled));
    let failed = io::Error::from(io::ErrorKind::StorageFull);
    assert!(matches!(ended_as(Err(failed), false), Outcome::Failed(_)));
}

#[test]
fn a_walk_over_another_view_gives_it_no_counts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let a = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let b = file(tmp.path(), "b.log", numbered(60).as_bytes());
    let mut shown = Paged::open(&a, None, 64).expect("open");
    let mut other = Paged::open(&b, None, 64).expect("open");
    while other.counted() < other.count() {
        other.count_next().expect("count");
    }
    assert!(!shown.absorb(other));
    assert_eq!(shown.counted(), 1);
    let mut clone = shown.try_clone().expect("clone");
    clone.count_next().expect("count");
    assert!(shown.absorb(clone));
    assert_eq!(shown.counted(), 2);
}

#[test]
fn may_hold_never_misses_what_find_matches() {
    assert!(may_hold("Error: DISK", "disk", false));
    assert!(!may_hold("Error: DISK", "disk", true));
    assert!(may_hold("\u{212A}elvin", "k", false), "a Kelvin sign folds to k");
    assert!(may_hold("\u{391}\u{3A3}", "\u{3C3}", false), "a final capital sigma folds to sigma");
    assert!(!may_hold("abc", "x", false));
}

fn key(sym: u32) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: repriseapp::Mods::default(), edit: None })
}

fn ctrl(sym: u32) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: repriseapp::Mods::CTRL, edit: None })
}

/// Notepad over 60 numbered lines in pages of 64 bytes, 7 or 8 lines each.
fn paged_np(dir: &Path) -> Notepad {
    let path = file(dir, "big.log", numbered(60).as_bytes());
    let mut np = Notepad::new(None);
    np.open_paged_with(&path, None, 64);
    assert!(np.paged.is_some(), "{:?}", np.asks.up().map(|(b, _)| &b.fields.text));
    np
}

fn enabled(np: &Notepad, t: usize, r: usize) -> bool {
    matches!(np.bar.menus[t][r], MenuItem::Entry { enabled: true, .. })
}

#[test]
fn a_file_over_the_open_limit_opens_read_only_with_edits_save_and_printing_greyed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("huge.log");
    let f = std::fs::File::create(&path).expect("create");
    std::io::Write::write_all(&mut &f, b"first line\nsecond\n").expect("write");
    f.set_len(crate::document::MAX_OPEN_BYTES + 1).expect("grow");
    let np = Notepad::new(Some(path.clone()));
    assert!(np.asks.is_empty());
    assert_eq!(np.title(), "huge.log (Read-only) - Notepad");
    assert!(np.edit.is_read_only());
    assert_eq!(np.edit.lines()[..2], ["first line", "second"]);
    assert_eq!(np.paged.as_ref().map(Paged::count), Some(33));
    for (t, r) in [
        (title::FILE, row::SAVE),
        (title::FILE, row::PREVIEW),
        (title::FILE, row::PRINT),
        (title::EDIT, row::CUT),
        (title::EDIT, row::PASTE),
        (title::EDIT, row::DELETE),
        (title::EDIT, row::REPLACE),
        (title::EDIT, row::TIME_DATE),
    ] {
        assert!(!enabled(&np, t, r), "row {t}.{r} is greyed");
    }
    for (t, r) in [
        (title::FILE, row::SAVE_AS),
        (title::EDIT, row::FIND),
        (title::EDIT, row::GOTO),
        (title::EDIT, row::SELECT_ALL),
    ] {
        assert!(enabled(&np, t, r), "row {t}.{r} stays");
    }
}

#[test]
fn typing_pasting_and_time_date_leave_a_paged_file_alone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let mut ctx = test_ctx();
    let before = np.edit.text();
    np.event(
        MAIN,
        Event::Key(KeyInput {
            sym: 0x78,
            utf8: Some("x".into()),
            mods: repriseapp::Mods::default(),
            edit: Some(EditKey::Insert("x".into())),
        }),
        &mut ctx,
    );
    np.event(MAIN, key(keysym::RETURN), &mut ctx);
    np.event(MAIN, key(keysym::F5), &mut ctx);
    np.event(MAIN, Event::Pasted("pasted".into()), &mut ctx);
    assert_eq!(np.edit.text(), before);
    assert!(!np.dirty());
}

#[test]
fn down_past_a_pages_last_line_shows_the_next_and_up_comes_back() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let mut ctx = test_ctx();
    for _ in 0..12 {
        np.event(MAIN, key(keysym::DOWN), &mut ctx);
    }
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(1));
    assert_eq!(np.bar_text(), "Ln 13, Col 1", "lines count from the file's start");
    assert_eq!(np.edit.selected_text(), "");
    let line = np.edit.lines()[np.edit.caret().line].clone();
    assert_eq!(line, "line 012");
    for _ in 0..12 {
        np.event(MAIN, key(keysym::UP), &mut ctx);
    }
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0));
    assert_eq!(np.bar_text(), "Ln 1, Col 1");
}

#[test]
fn ctrl_end_and_ctrl_home_show_the_files_last_and_first_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let mut ctx = test_ctx();
    np.event(MAIN, ctrl(keysym::END), &mut ctx);
    np.finish_walk();
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(8));
    assert_eq!(np.bar_text(), "Ln 61, Col 1", "after the last break");
    np.event(MAIN, ctrl(keysym::HOME), &mut ctx);
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0));
}

#[test]
fn a_page_turn_that_does_not_read_in_time_keeps_the_page_and_shows_it_once_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let first = np.edit.text();
    let (release, gate) = std::sync::mpsc::channel();
    np.walk_gate = Some(gate);
    let mut ctx = test_ctx();
    np.event(MAIN, key(keysym::PAGE_DOWN), &mut ctx);
    np.event(MAIN, key(keysym::PAGE_DOWN), &mut ctx);
    assert!(np.walking());
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0));
    assert_eq!(np.edit.text(), first);
    release.send(()).expect("the walk waits");
    np.finish_walk();
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(1));
    assert!(np.edit.text().starts_with("line 008"), "{}", np.edit.text());
}

#[test]
fn a_page_turn_notes_a_file_grown_since_it_opened_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    append(&tmp.path().join("big.log"), b"grown\n");
    np.turn_to(1, At::Top);
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert!(text.is_some_and(|t| t.contains("has grown")));
    np.asks.withdraw(|_| true);
    np.turn_to(2, At::Top);
    np.finish_walk();
    assert!(np.asks.is_empty());
}

#[test]
fn save_as_notes_a_file_grown_since_it_opened() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    append(&tmp.path().join("big.log"), b"grown\n");
    np.saveas_dialog();
    let copy = tmp.path().join("copy.log");
    np.saveas_write(copy.clone(), None);
    np.finish_walk();
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert!(text.is_some_and(|t| t.contains("has grown")));
    assert_eq!(std::fs::read(&copy).expect("read"), numbered(60).as_bytes());
}

#[test]
fn save_as_keeps_the_caret_when_the_copy_shows_after_the_wait() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    np.turn_to(3, At::Line(2));
    np.finish_walk();
    let bar = np.bar_text();
    np.saveas_dialog();
    np.saveas_write(tmp.path().join("copy.log"), None);
    let (release, gate) = std::sync::mpsc::channel();
    np.walk_gate = Some(gate);
    np.finish_walk();
    assert!(np.walking(), "the copy's page is read past the wait");
    release.send(()).expect("the walk waits");
    np.finish_walk();
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(3));
    assert_eq!(np.bar_text(), bar);
}

#[test]
fn save_as_onto_the_file_shown_looks_at_it_on_the_walk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let own = tmp.path().join("big.log");
    np.saveas_dialog();
    let (release, gate) = std::sync::mpsc::channel();
    np.walk_gate = Some(gate);
    np.saveas_write(own.clone(), None);
    assert!(np.walking());
    release.send(()).expect("the walk waits");
    np.finish_walk();
    assert!(np.asks.is_empty());
    assert_eq!(np.title(), "big.log (Read-only) - Notepad");
    assert_eq!(std::fs::read(&own).expect("read"), numbered(60).as_bytes());
}

#[test]
fn the_wheel_past_a_pages_end_shows_the_next_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let ctx = test_ctx();
    assert!(np.scroll(3, &ctx), "a short page cannot scroll, so it turns");
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(1));
    assert!(np.scroll(-3, &ctx));
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0));
    assert!(!np.scroll(-3, &ctx), "nothing before the first page");
}

#[test]
fn find_next_reads_on_through_the_pages_and_wraps_to_the_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let opts = |down| multiedit::FindOpts { match_case: false, down };
    np.last_query = Some(("LINE 047".into(), opts(true)));
    np.find_next(false);
    np.finish_walk();
    assert_eq!(np.edit.selected_text(), "line 047");
    assert_eq!(np.bar_text(), "Ln 48, Col 9");
    np.last_query = Some(("line 003".into(), opts(true)));
    np.find_next(false);
    np.finish_walk();
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0));
    np.last_query = Some(("line 050".into(), opts(false)));
    np.find_next(false);
    np.finish_walk();
    assert_eq!(np.edit.selected_text(), "line 050");
    np.last_query = Some(("missing".into(), opts(true)));
    np.open_finder(crate::FIND);
    let (release, gate) = std::sync::mpsc::channel();
    np.walk_gate = Some(gate);
    np.event(crate::FIND, key(keysym::RETURN), &mut test_ctx());
    let over = |np: &Notepad| np.parent(np.asks.win().expect("a box"));
    np.walk_woke_at(std::time::Instant::now() + reprisekit::controls::copyprogress::SHOW_AFTER);
    assert_eq!(over(&np), Some(crate::FIND), "the box of the search");
    release.send(()).expect("the walk waits");
    np.finish_walk();
    assert!(matches!(np.asks.up(), Some((_, crate::Ask::NotFound))));
    assert_eq!(over(&np), Some(crate::FIND), "the keyboard goes back to Find");
}

#[test]
fn go_to_reaches_a_line_on_another_page_and_says_one_past_the_end_is_out_of_range() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    np.goto = Some(crate::goto_form("1"));
    np.go_to_line("40");
    np.finish_walk();
    assert!(np.goto.is_none());
    assert_eq!(np.edit.lines()[np.edit.caret().line], "line 039");
    assert_eq!(np.bar_text(), "Ln 40, Col 1");
    np.go_to_line("61");
    np.finish_walk();
    assert_eq!(np.bar_text(), "Ln 61, Col 1", "the empty line after the last break");
    np.go_to_line("62");
    np.finish_walk();
    assert_eq!(np.bar_text(), "Ln 61, Col 1", "a refused line leaves the caret");
    assert!(matches!(np.asks.up(), Some((_, crate::Ask::Error))));
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut fresh = paged_np(tmp.path());
    fresh.go_to_line("62");
    fresh.finish_walk();
    assert!(
        matches!(fresh.asks.up(), Some((_, crate::Ask::Error))),
        "a line past the end found by counting says so too"
    );
}

#[test]
fn save_as_copies_the_file_and_the_view_goes_on_from_the_copy() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    np.turn_to(3, At::Line(2));
    np.finish_walk();
    np.saveas_dialog();
    let encoding = np.saveas.as_ref().and_then(|d| d.extra()).and_then(|f| f.enabled("encoding"));
    assert_eq!(encoding, Some(false));
    let copy = tmp.path().join("copy.log");
    np.saveas_write(copy.clone(), None);
    np.finish_walk();
    assert!(np.asks.is_empty());
    assert_eq!(std::fs::read(&copy).expect("read"), numbered(60).as_bytes());
    assert_eq!(np.title(), "copy.log (Read-only) - Notepad");
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(3));
    assert_eq!(held(&tmp.path().join("big.log")), 0);
    let own = tmp.path().join("copy.log");
    np.saveas_dialog();
    np.saveas_write(own.clone(), None);
    assert_eq!(std::fs::read(&own).expect("read"), numbered(60).as_bytes());
}

#[test]
fn a_copy_asks_about_a_file_that_got_its_name_while_it_was_written() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let copy = tmp.path().join("copy.log");
    np.saveas_dialog();
    for theirs in ["theirs", "theirs again"] {
        let (release, gate) = std::sync::mpsc::channel();
        np.walk_gate = Some(gate);
        match np.asks.is_empty() {
            true => drop(np.saveas_write(copy.clone(), None)),
            false => drop(np.answer_box(Some(0))),
        }
        std::fs::write(&copy, theirs).expect("write");
        release.send(()).expect("the walk waits");
        np.finish_walk();
        assert!(matches!(np.asks.up(), Some((_, crate::Ask::Overwrite(p, _))) if *p == copy));
        assert_eq!(std::fs::read_to_string(&copy).expect("read"), theirs);
    }
    np.answer_box(Some(0));
    np.finish_walk();
    assert_eq!(std::fs::read(&copy).expect("read"), numbered(60).as_bytes());
    assert_eq!(np.title(), "copy.log (Read-only) - Notepad");
}

#[test]
fn a_text_drag_is_refused_over_a_paged_file_and_a_file_drag_taken() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let mut ctx = test_ctx();
    let enter = |files: bool| Event::DragEnter {
        x: 40,
        y: 40,
        offered: repriseapp::Offered { files, link: false, text: true },
        source: repriseapp::Actions::ALL,
        action: None,
        own: false,
    };
    np.event(MAIN, enter(false), &mut ctx);
    assert!(np.hover.is_none());
    np.event(MAIN, enter(true), &mut ctx);
    assert!(np.hover.is_some());
}

#[test]
fn a_paged_file_sits_on_its_pixels_in_every_look() {
    use reprisekit::interface::Interface;
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    np.settings.status_bar = true;
    np.metrics.wrap = false;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        ctx.caret_on = false;
        ctx.size = (360, 200);
        np.follow(&ctx);
        np.turn_to(0, At::Top);
        let mut first = Canvas::new(360, 200);
        np.draw_main(&mut first, &ctx);
        got.push((format!("{look:?} first page"), reprisekit::pins::fnv(&first)));
        np.last_query =
            Some(("line 020".into(), multiedit::FindOpts { match_case: true, down: true }));
        np.find_next(false);
        np.finish_walk();
        ctx.caret_on = true;
        let mut found = Canvas::new(360, 200);
        np.draw_main(&mut found, &ctx);
        got.push((format!("{look:?} found on page 3"), reprisekit::pins::fnv(&found)));
    }
    reprisekit::check_pins!("paged", &got);
}

#[test]
fn replace_all_from_a_replace_left_open_changes_nothing_and_closing_asks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "big.log", numbered(60).as_bytes());
    let mut np = Notepad::new(None);
    np.open_finder(crate::REPLACE_WIN);
    np.open_paged_with(&path, None, 64);
    let mut ctx = test_ctx();
    if let Some(f) = np.finder_form_mut(crate::REPLACE_WIN) {
        f.set_text(finddlg::QUERY, "line");
        f.set_text(finddlg::WITH, "X");
    }
    np.finder_outcome(form::Event::Pressed(finddlg::REPLACE_ALL), &ctx);
    assert!(np.edit.text().starts_with("line 000"));
    assert!(!np.dirty() && !np.edit.can_undo());
    assert!(!np.save(), "Save writes nothing over a file shown a page at a time");
    assert_eq!(std::fs::read(&path).expect("read"), numbered(60).as_bytes());
    let closed = np.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(closed.quit && np.asks.is_empty());
}

#[test]
fn a_file_that_reads_past_the_limit_but_says_it_is_small_gets_the_too_large_box() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "small.log", b"abc\n");
    let mut np = Notepad::new(None);
    np.land(path.clone(), ((crate::opening::page(&path, None), None), None), None);
    assert!(np.paged.is_none());
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert!(text.is_some_and(|t| t.contains("too large for Notepad")));
}

#[test]
fn find_matches_across_a_page_cut_inside_a_line_and_col_counts_the_whole_line() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let a = |n| "a".repeat(n);
    let alone = format!("{}NEEDLE{}", a(45), a(40));
    let one_below = format!("{}NEEDLE{}NEEDLE{}", a(45), a(14), a(20));
    let one_above = format!("{}NEEDLE{}NEEDLE{}", a(33), a(6), a(40));
    // The part of the match on its first page, which ends at column 48.
    let cut = (2, "NEE", "Ln 1, Col 49");
    let (below, above) = ((4, "NEEDLE", "Ln 1, Col 72"), (2, "NEEDLE", "Ln 1, Col 40"));
    for (text, from, down, found) in [
        (&alone, 1, true, [cut, cut, cut]),
        (&alone, 2, true, [cut, cut, cut]),
        (&alone, 2, false, [cut, cut, cut]),
        (&alone, 3, false, [cut, cut, cut]),
        (&alone, 5, false, [cut, cut, cut]),
        (&one_below, 1, true, [cut, below, cut]),
        (&one_below, 3, false, [cut, below, cut]),
        (&one_above, 1, true, [above, cut, above]),
    ] {
        let path = file(tmp.path(), "one.txt", text.as_bytes());
        let mut np = Notepad::new(None);
        np.open_paged_with(&path, None, 16);
        np.turn_to(1, At::Top);
        assert_eq!(np.bar_text(), "Ln 1, Col 17", "page 2 starts 16 characters in");
        np.turn_to(from, At::Top);
        np.finish_walk();
        assert_eq!(np.paged.as_ref().map(|p| p.page), Some(from));
        np.last_query = Some(("needle".into(), FindOpts { match_case: false, down }));
        for (n, (page, selected, bar)) in found.into_iter().enumerate() {
            np.find_next(false);
            np.finish_walk();
            let row = format!("{text} from {from}, down {down}, press {n}");
            assert_eq!(np.paged.as_ref().map(|p| p.page), Some(page), "{row}");
            assert_eq!(np.edit.selected_text(), selected, "{row}");
            assert_eq!(np.bar_text(), bar, "{row}");
            assert!(np.asks.is_empty(), "{row}");
        }
    }
}

#[test]
fn a_cr_file_pages_by_its_cr_breaks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let text = numbered(60);
    let path = file(tmp.path(), "mac.txt", text.replace('\n', "\r").as_bytes());
    let mut p = Paged::open(&path, None, 64).expect("open");
    assert_eq!(texts(&mut p).join("\n"), text);
    let (k, at) = locate(&mut p, 40).expect("read").expect("a line");
    assert_eq!(p.read(k).expect("read").text.lines().nth(at), Some("line 040"));
}

#[test]
fn a_text_or_a_copy_saved_into_a_folder_of_someone_else_names_the_missing_permission() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let shut = tmp.path().join("shut");
    std::fs::create_dir(&shut).expect("mkdir");
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o555)).expect("chmod");
    let why = format!("you do not have permission to save in {}.", shut.display());
    for mut np in [Notepad::new(None), paged_np(tmp.path())] {
        np.saveas_write(shut.join("a.txt"), None);
        np.finish_walk();
        let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
        assert_eq!(text, Some(format!("a.txt was not saved: {why}")));
    }
}

#[test]
fn a_copy_whose_file_cannot_be_read_names_that_file_and_not_the_folder_it_goes_into() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let unread = File::options().write(true).open(tmp.path().join("big.log")).expect("open");
    np.paged.as_mut().expect("paged").file = unread;
    np.saveas_write(tmp.path().join("a.txt"), None);
    np.finish_walk();
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert_eq!(text.as_deref(), Some("Notepad cannot read big.log.\nBad file descriptor."));
}

#[test]
fn a_copy_the_view_cannot_follow_keeps_the_original_and_says_so() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let gone = tmp.path().join("gone.log");
    let opened = Paged::open(&gone, None, PAGE_BYTES).map(|p| (p, None));
    np.adopt_copy(&gone, opened);
    assert_eq!(np.title(), "big.log (Read-only) - Notepad");
    assert!(np.paged.as_ref().is_some_and(|p| p.is(&tmp.path().join("big.log"))));
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert!(text.is_some_and(|t| t.contains("cannot open the copy")));
}

#[test]
fn a_long_walk_takes_no_input_and_its_box_cancels_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = file(tmp.path(), "a.log", numbered(60).as_bytes());
    let mut np = Notepad::new(None);
    np.open_paged_with(&path, None, 16);
    let (go, gate) = std::sync::mpsc::channel();
    np.walk_gate = Some(gate);
    let mut ctx = test_ctx();
    np.event(MAIN, ctrl(keysym::END), &mut ctx);
    assert!(np.walking(), "the count toward the last page runs on a walk");
    np.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(np.edit.caret(), multiedit::Pos::default());
    np.answered(Ask::Walk, None);
    go.send(()).expect("the walk waits");
    np.finish_walk();
    assert!(!np.walking());
    assert_eq!(np.paged.as_ref().map(|p| p.page), Some(0), "the page shown stays");
}

#[test]
fn a_cancelled_walk_stuck_in_a_read_says_so_and_lets_the_window_close() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut np = paged_np(tmp.path());
    let path = tmp.path().join("big.log");
    let view = np.paged.as_ref().expect("paged").try_clone().expect("clone");
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let (gone, returned) = std::sync::mpsc::channel::<()>();
    let walk = Walk::spawn(
        view,
        1,
        move |_, _| {
            let _ = blocked.recv();
            Ok(Outcome::Cancelled)
        },
        move || {
            let _ = gone.send(());
        },
    )
    .expect("start");
    np.walk_on(walk);
    let mut ctx = test_ctx();
    assert!(
        !np.event(MAIN, Event::CloseRequest, &mut ctx).quit,
        "a walk under way holds the close box back"
    );
    np.answered(Ask::Walk, None);
    np.walk_woke_at(std::time::Instant::now() + std::time::Duration::from_secs(3));
    let text = np.asks.up().map(|(b, _)| b.fields.text.clone());
    assert!(text.is_some_and(|t| t.contains("does not respond")));
    assert!(
        np.event(MAIN, Event::CloseRequest, &mut ctx).quit,
        "a cancelled walk lets the close box through"
    );
    assert_eq!(held(&path), 2, "the walk's fd stays open while its read is stuck");
    drop(np);
    release.send(()).expect("the walk still waits");
    while returned.recv().is_ok() {}
    assert_eq!(held(&path), 0, "the walk's fd closes when its read returns");
}
