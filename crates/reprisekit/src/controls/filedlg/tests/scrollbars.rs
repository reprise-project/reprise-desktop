use super::*;
use crate::controls::combo::ListItem;

fn on_thumb(hit: Option<Hit>) -> bool {
    use crate::controls::treeview;
    let bar = match hit {
        Some(Hit::Shell(shellview::Hit::VBar(b) | shellview::Hit::HBar(b))) => b,
        Some(Hit::NavPane(treeview::Hit::VBar(b) | treeview::Hit::HBar(b))) => b,
        Some(Hit::PlacesBar(b)) => b,
        Some(Hit::LookIn(combo::Hit::Bar(b)) | Hit::FileType(combo::Hit::Bar(b))) => b,
        _ => return false,
    };
    matches!(bar, BarHit::Thumb(_))
}

/// Presses the thumb of `bar`, moves past the bar's end and off its side, and lets go, as a host
/// hands the events on. With the button up the pointer scrolls nothing.
pub(super) fn drag_to_end(d: &mut FileDlg, t: &TextRenderer, px: u32, r: Rect, bar: Rect) {
    let (at, hit) = (bar.y..bar.bottom())
        .flat_map(|y| (bar.x..bar.right()).map(move |x| (x, y)))
        .map(|at| (at, d.hit(t, px, r, at.0, at.1)))
        .find(|(_, hit)| on_thumb(*hit))
        .expect("a thumb");
    if d.press_with(t, px, r, hit, press_at(at), false).is_none() {
        d.click_at(r, hit, Mods::default(), at);
    }
    let end = (bar.right() + 40, bar.bottom() + 40);
    let ev = d.motion(t, px, r, end.0, end.1);
    assert!(matches!(ev, Event::Redraw), "{hit:?}: {ev:?}");
    d.release_with(t, px, r, end.0, end.1);
    let tops = |d: &FileDlg| {
        let lists = (d.lookin.top, d.filetype.top);
        let tree = &d.chrome.tree;
        (d.shell_offset(), d.places.top, tree.top, tree.left, lists)
    };
    let there = tops(d);
    d.motion(t, px, r, at.0, at.1);
    assert_eq!(tops(d), there, "{hit:?}: the button is up");
}

fn many(mode: Mode) -> FileDlg {
    let mut d = multi(DlgMode::Open, true);
    let names: Vec<String> = (0..200).map(|i| format!("{i:03}.txt")).collect();
    d.set_listing(folder(2, None, names.iter().map(|n| file(n)).collect()));
    d.shell.set_mode(mode);
    d
}

#[test]
fn the_file_lists_thumb_follows_the_pointer_to_the_last_file() {
    let t = text();
    for mode in [Mode::List, Mode::Details, Mode::Icons] {
        let mut d = many(mode);
        let lay = d.shell_layout(R, &d.drawn.controls.get());
        let bar = lay.vscroll.or(lay.hscroll).expect("a bar");
        drag_to_end(&mut d, &t, 11, R, bar);
        let lay = d.shell_layout(R, &d.drawn.controls.get());
        let end = match mode {
            Mode::List => (0, lay.content.0 - lay.body.width),
            _ => (lay.max_top, 0),
        };
        assert_eq!(d.shell_offset(), end, "{mode:?}");
    }
}

#[test]
fn a_covered_window_lets_the_thumb_go() {
    let t = text();
    let mut d = many(Mode::Details);
    let hit = Some(Hit::Shell(shellview::Hit::VBar(BarHit::Thumb(2))));
    d.click_at(R, hit, Mods::default(), (0, 0));
    assert!(d.thumb.is_some());
    d.cancel_pointer();
    d.motion(&t, 11, R, 400, 400);
    assert_eq!(d.shell.top, 0);
}

#[test]
fn the_places_bars_thumb_follows_the_pointer() {
    let t = text();
    let mut d = sample();
    let place = d.places.places[0].clone();
    d.set_places(vec![place; 20], vec![None; 20]);
    let cm = d.drawn.controls.get();
    let lay = d.layout(&t, 11, R, &cm);
    let bar = Rect::new(lay.places.right() - 20, lay.places.y, 20, lay.places.height);
    drag_to_end(&mut d, &t, 11, R, bar);
    let last = *d.layout(&t, 11, R, &cm).places_rects.last().unwrap();
    assert!(!last.is_empty(), "the last place shows");
}

#[test]
fn the_dropped_lists_thumbs_follow_the_pointer() {
    let t = text();
    let rows: Vec<ListItem> =
        (0..40).map(|i| ListItem::shell(format!("row {i}"), None, 0)).collect();
    let mut d = multi(DlgMode::Open, false);
    (d.lookin.items, d.filetype.items) = (rows.clone(), rows);
    d.filetype.rows = 8;
    let cm = d.drawn.controls.get();

    d.click(R, Some(Hit::LookIn(combo::Hit::Drop)), Mods::default());
    let bar = d.layout(&t, 11, R, &cm).lookin.scrollbar.expect("a bar");
    drag_to_end(&mut d, &t, 11, R, bar);
    assert_eq!(d.lookin.top, 40 - d.lookin.rows);
    assert!(d.lookin.open.is_some(), "the list stays open");
    d.lookin.open = None;

    d.click(R, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    let bar = d.layout(&t, 11, R, &cm).filetype.scrollbar.expect("a bar");
    drag_to_end(&mut d, &t, 11, R, bar);
    assert_eq!(d.filetype.top, 40 - d.filetype.rows);
}
