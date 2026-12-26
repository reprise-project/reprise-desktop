use super::*;

#[test]
fn entering_a_folder_asks_for_a_listing() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![dir("Docs"), file("a.txt")]));
    let out = d.key(R, form::Key::Enter, None, Mods::default());
    assert!(
        matches!(out, Event::NeedListing(900)),
        "the entry's own id, not one this module minted: {out:?}"
    );
    assert_eq!(d.folder(), Some(1));
}

#[test]
fn back_to_a_folder_that_cannot_be_listed_keeps_both_stacks() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![]));
    d.set_listing(folder(2, Some(1), vec![]));
    d.set_listing(folder(3, Some(2), vec![]));
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(2)));
    d.listing_failed(2);
    assert_eq!(d.folder(), Some(3));
    assert!(d.chrome.nav.buttons.can_back, "Back stays live");
    assert!(!d.chrome.nav.buttons.can_forward, "Forward stays greyed");
    d.set_listing(folder(4, Some(3), vec![]));
    assert!(matches!(d.nav(Nav::Forward), Event::None), "entering folder 4 leaves nothing ahead");
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(3)));
    d.set_listing(folder(3, Some(2), vec![]));
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(2)));
}

#[test]
fn a_jump_to_a_folder_that_cannot_be_listed_keeps_both_stacks() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![]));
    d.set_listing(folder(2, Some(1), vec![]));
    d.set_listing(folder(3, Some(2), vec![]));
    assert!(matches!(d.jump(-2), Event::NeedListing(1)));
    d.listing_failed(1);
    assert!(matches!(d.nav(Nav::Forward), Event::None));
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(2)));
}

/// The presses, the folder asked for, the one that landed, and the history then.
type Case<'a> = (&'a [Nav], FolderId, FolderId, &'a [(isize, FolderId)]);

#[test]
fn a_press_while_a_folder_loads_counts_from_the_folder_asked_for() {
    const BACK: Nav = Nav::Back;
    const FORWARD: Nav = Nav::Forward;
    let cases: [Case; 5] = [
        (&[BACK], 2, 2, &[(1, 3), (0, 2), (-1, 1)]),
        (&[BACK, BACK], 1, 1, &[(2, 3), (1, 2), (0, 1)]),
        (&[BACK], 2, 9, &[(0, 9), (-1, 3), (-2, 2), (-3, 1)]),
        (&[BACK, BACK, FORWARD], 2, 2, &[(1, 3), (0, 2), (-1, 1)]),
        (&[BACK, FORWARD], 3, 3, &[(0, 3), (-1, 2), (-2, 1)]),
    ];
    for (presses, asked, landed, history) in cases {
        let mut d = sample();
        for id in 1..=3 {
            d.set_listing(folder(id, None, vec![]));
        }
        let mut last = Event::None;
        for &p in presses {
            last = d.nav(p);
        }
        assert!(matches!(last, Event::NeedListing(id) if id == asked), "{presses:?}: {last:?}");
        assert_eq!(d.chrome.nav.buttons.can_back, asked > 1, "{presses:?}: Back while it loads");
        assert_eq!(d.chrome.nav.buttons.can_forward, asked < 3, "{presses:?}: and Forward");
        d.set_listing(folder(landed, None, vec![]));
        assert_eq!(walked(&d), history, "{presses:?} to {landed}");
    }
}

#[test]
fn relisting_the_shown_folder_adds_no_back_step() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![]));
    d.set_listing(folder(2, Some(1), vec![]));
    d.set_listing(folder(2, Some(1), vec![file("b.txt")]));
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(1)), "Back goes to folder 1");
    assert!(matches!(d.nav(Nav::Back), Event::None), "one Back step only");
}

#[test]
fn forward_returns_to_the_folder_back_left_until_another_folder_is_entered() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![]));
    d.set_listing(folder(2, Some(1), vec![]));
    assert!(matches!(d.nav(Nav::Forward), Event::None), "nothing ahead yet");
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(1)));
    d.set_listing(folder(1, None, vec![]));
    assert!(matches!(d.nav(Nav::Forward), Event::NeedListing(2)));
    d.set_listing(folder(2, Some(1), vec![]));
    assert!(matches!(d.nav(Nav::Back), Event::NeedListing(1)), "Forward keeps the Back step");
    d.set_listing(folder(1, None, vec![]));
    d.set_listing(folder(3, Some(1), vec![]));
    assert!(
        matches!(d.nav(Nav::Forward), Event::None),
        "entering folder 3 drops folder 2 from Forward"
    );
}

#[test]
fn backspace_goes_up_outside_the_file_name_field() {
    let mut d = sample();
    d.set_listing(folder(2, Some(1), vec![file("b.txt")]));
    let bs = || form::Key::Edit(EditKey::Backspace { word: false });
    for (focus, key) in [(Focus::Shell, bs()), (Focus::ToolBar, form::Key::Backspace)] {
        d.focus = focus;
        let ev = d.key(R, key, None, Mods::default());
        assert!(matches!(ev, Event::NeedListing(1)), "{focus:?}: {ev:?}");
    }
    d.focus = Focus::FileName;
    d.set_file_name("b.txt");
    assert!(matches!(d.key(R, bs(), None, Mods::default()), Event::Redraw));
    assert_eq!(d.file_name(), "", "the field deletes its selected name");
}

#[test]
fn a_column_sorted_in_recent_items_carries_to_the_next_folder() {
    let names = |d: &FileDlg| d.entries().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let mut d = sample();
    d.restore(Remembered {
        mode: Mode::Details,
        sort: shellview::Field::Name,
        ascending: false,
        hidden: false,
    });
    d.set_listing(folder(1, None, vec![file("a.txt"), file("b.txt")]));
    d.set_listing_by_use(folder(2, None, vec![file("m.txt"), file("a.txt")]));
    shellview::sort_by_column(&mut d.shell, 0);
    assert_eq!(names(&d), ["a.txt", "m.txt"]);
    assert!(d.remembered().ascending, "a closing dialog keeps the click");
    d.set_listing(folder(3, None, vec![file("d.txt"), file("c.txt")]));
    assert_eq!(names(&d), ["c.txt", "d.txt"], "Name ascending, as clicked");
    assert!(d.remembered().ascending);
}

#[test]
fn recent_items_keep_the_hosts_last_used_order_and_the_next_folder_sorts_as_before() {
    let names = |d: &FileDlg| d.entries().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let mut d = sample();
    d.restore(Remembered {
        mode: Mode::Details,
        sort: shellview::Field::Name,
        ascending: false,
        hidden: false,
    });
    d.set_listing(folder(1, None, vec![file("a.txt"), file("b.txt")]));
    assert_eq!(names(&d), ["b.txt", "a.txt"]);
    let used = || vec![file("m.txt"), file("z.txt"), file("a.txt")];
    d.set_listing_by_use(folder(2, None, used()));
    assert_eq!(names(&d), ["m.txt", "z.txt", "a.txt"], "last used first");
    d.set_listing_by_use(folder(2, None, used()));
    assert_eq!(names(&d), ["m.txt", "z.txt", "a.txt"], "a relist keeps it");
    assert!(!d.remembered().ascending, "the next dialog sorts as the folders did");
    d.set_listing(folder(3, None, vec![file("c.txt"), file("d.txt")]));
    assert_eq!(names(&d), ["d.txt", "c.txt"]);
}
