use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::pointer::WHEEL_ROWS;
use crate::testink::dark_box;

fn line(key: &str, volume: usize, balance: Option<usize>, check: Check) -> Line {
    Line {
        key: key.into(),
        title: key.into(),
        volume,
        balance,
        check,
        checked: false,
        live: true,
        boost: false,
        output: None,
    }
}

/// The output device and two programs, the second mono.
fn lines() -> Vec<Line> {
    vec![
        line("master", 14, Some(10), Check::MuteAll),
        line("firefox", 16, Some(5), Check::Mute),
        line("mpv", 8, None, Check::Mute),
    ]
}

fn lay_in(m: &Mixer, theme: &Theme, body: Rect) -> Layout {
    let text = TextRenderer::load(&theme.fonts);
    layout(m, theme, &text, body)
}

fn lay(m: &Mixer) -> Layout {
    let (w, h) = m.size(&Theme::default());
    lay_in(m, &Theme::default(), Rect::new(0, 20, w, h))
}

fn col(l: &Layout, i: usize) -> &ColumnLayout {
    l.columns[i].as_ref().expect("column shown")
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

#[test]
fn a_readers_focus_moves_to_a_trackbar_or_box_without_moving_it() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let (x, y) = mid(col(&l, 1).volume.bounds);
    let volume = m.columns[1].volume.pos;
    assert_eq!(m.focus_at(&l, x, y), Event::Redraw);
    assert_eq!(m.focus, Focus::Volume(1));
    assert!(m.cues, "the focus ring shows");
    assert_eq!(m.columns[1].volume.pos, volume, "the thumb stays");
    assert_eq!(m.focus_at(&l, x, y), Event::None, "already there");
    let (x, y) = mid(col(&l, 2).check);
    assert_eq!(m.focus_at(&l, x, y), Event::Redraw);
    assert_eq!(m.focus, Focus::Check(2));
    assert!(!m.columns[2].checked, "the box is not flipped");
    let (x, y) = mid(col(&l, 2).balance.bounds);
    assert_eq!(
        m.focus_at(&l, x, y),
        Event::None,
        "a mono line's balance is greyed"
    );
}

#[test]
fn the_body_fits_its_columns() {
    assert_eq!(
        Mixer::new(&lines(), false).size(&Theme::default()),
        (135 + 2 * 105, 225)
    );
    assert_eq!(
        Mixer::new(&lines(), true).size(&Theme::default()),
        (345, 252)
    );
    let rec = [line("mic", 10, None, Check::Select)];
    assert_eq!(
        Mixer::new(&rec, false).size(&Theme::default()),
        (106, 225),
        "never under 106"
    );
    let rec2 = [rec[0].clone(), line("mix", 10, None, Check::Select)];
    assert_eq!(Mixer::new(&rec2, false).size(&Theme::default()).0, 210);
    assert_eq!(
        Mixer::new(&lines()[..1], false).size(&Theme::default()).0,
        135
    );
    assert_eq!(Mixer::new(&[], false).size(&Theme::default()).0, MIN_W);
}

#[test]
fn the_device_column_stacks_title_balance_volume_and_check() {
    let m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let c = col(&l, 0);
    assert_eq!(c.rect, Rect::new(0, 20, 135, 225));
    assert_eq!(c.title, Rect::new(6, 31, 123, 13));
    assert_eq!(c.underline, Some(Rect::new(6, 51, 121, 2)));
    assert_eq!(c.balance_label.y, 61);
    assert_eq!(c.balance.bounds.y, 79);
    assert_eq!(c.balance.channel, Rect::new(46, 86, 44, 4));
    assert_eq!(c.balance.ticks[BALANCE_CENTRE], 68, "centred under 67.5");
    assert_eq!(
        c.speakers,
        [Rect::new(22, 80, 16, 16), Rect::new(98, 80, 16, 16)]
    );
    assert_eq!(c.volume_label.y, 114);
    assert_eq!(c.volume.bounds, Rect::new(53, 137, 31, 75));
    assert_eq!(c.volume.channel.x, 66);
    assert_eq!(c.check, Rect::new(6, 223, 13, 13));
    assert_eq!(c.separator, None);
    assert_eq!(l.bar, None);
    assert_eq!(l.advanced, None);
}

#[test]
fn the_other_columns_follow_in_slots_and_share_a_title_line() {
    let m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let c = col(&l, 1);
    assert_eq!(c.rect.x, 140);
    assert_eq!(c.title.x, 146);
    assert_eq!(c.underline, None);
    assert_eq!(c.balance.channel.x, 169);
    assert_eq!(c.volume.channel.x, 189);
    assert_eq!(c.volume.bounds.x, 176);
    assert_eq!(c.check.x, 146);
    assert_eq!(
        c.separator,
        Some(Rect::new(137, 22, 2, 223)),
        "the line after the device column runs the body's height"
    );
    assert_eq!(col(&l, 2).rect.x, 245);
    assert_eq!(col(&l, 2).separator, Some(Rect::new(242, 61, 2, 184)));
    assert_eq!(l.title_line, Some(Rect::new(146, 51, 345 - 146, 2)));

    let rec = [
        line("mix", 10, Some(10), Check::Select),
        line("mic", 10, Some(10), Check::Select),
    ];
    let m = Mixer::new(&rec, false);
    let l = lay(&m);
    assert_eq!(col(&l, 0).rect.x, 5, "a slot with no line opens the body");
    assert_eq!(col(&l, 0).separator, None);
    assert_eq!(col(&l, 1).separator, Some(Rect::new(107, 61, 2, 184)));
    assert_eq!(l.title_line.map(|r| r.x), Some(11));
}

#[test]
fn the_volume_ticks_fall_every_tenth_position() {
    let m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let v = &col(&l, 0).volume;
    let ticks: Vec<i32> = (0..STEPS).step_by(10).map(|i| v.ticks[i]).collect();
    assert_eq!(ticks, [206, 196, 185, 174, 164, 153, 142]);
    assert_eq!(v.tick_every, 10);
}

#[test]
fn the_volume_thumb_takes_the_looks_width() {
    let m = Mixer::new(&lines(), false);
    let blue = theme_for(Interface::Blue);
    let thumb = blue.look.controls_at_100().vtrack_thumb;
    let (w, h) = m.size(&Theme::default());
    let l = lay_in(&m, &blue, Rect::new(0, 0, w, h));
    let v = &col(&l, 0).volume;
    assert_eq!(v.thumb.width, thumb);
    assert_eq!(v.bounds.width, trackbar::vertical_width(thumb));
    assert_eq!(v.channel.x, 66, "the channel stays on the centre line");
    assert_eq!(
        v.channel.x - v.thumb.x,
        (thumb - v.channel.width) / 2,
        "the channel runs down the thumb's middle"
    );
}

#[test]
fn the_volume_channel_takes_the_height_the_body_leaves() {
    let m = Mixer::new(&lines(), false);
    let (w, h) = Mixer::new(&lines(), true).size(&Theme::default());
    let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, w, h));
    assert_eq!(
        col(&l, 0).volume.bounds.height,
        75 + 27,
        "no Advanced row: 27 px more"
    );
    let mut adv = Mixer::new(&lines(), true);
    let l = lay_in(&adv, &Theme::default(), Rect::new(0, 0, w, h));
    assert_eq!(col(&l, 0).volume.bounds.height, 75);
    assert_eq!(l.advanced.unwrap().bottom(), h - 5);
    adv.advanced = false;
    let l = lay_in(&adv, &Theme::default(), Rect::new(0, 0, w, 100));
    assert_eq!(col(&l, 0).volume.bounds.height, 40, "never under 40");
}

#[test]
fn advanced_controls_put_a_button_under_the_first_column() {
    let m = Mixer::new(&lines(), true);
    let l = lay(&m);
    assert_eq!(l.advanced, Some(Rect::new(6, 244, 83, 23)));
    assert_eq!(hit(&m, &l, 20, 250), Hit::Advanced);
}

#[test]
fn a_narrow_body_scrolls_the_columns() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, 250, 260));
    assert_eq!(l.shown, 2);
    assert!(l.columns[2].is_none());
    let bar = l.bar.expect("a scrollbar");
    assert_eq!(bar.bottom(), 260);
    assert_eq!(bar.width, 250);
    let fwd = (bar.right() - 4, bar.y + 4);
    assert_eq!(m.press(&l, fwd.0, fwd.1), Event::Redraw);
    assert_eq!(m.first, 1);
    assert_eq!(m.press(&l, fwd.0, fwd.1), Event::Redraw);
    assert_eq!(m.first, 1, "stops with the last column shown");
}

#[test]
fn a_column_scrolled_out_publishes_beyond_the_view_and_a_reveal_scrolls_it_in() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, 250, 260));
    assert_eq!(l.shown, 2);
    let out = l.beyond[2].as_ref().expect("column 2 placed");
    assert_eq!(out.rect.x, col(&l, 1).rect.right() + SLOT);
    assert!(out.rect.x >= l.view.right(), "right of the view");
    assert!(l.beyond[0].is_none() && l.beyond[1].is_none());
    let mut tree = Tree::window("Volume Control", (250, 260));
    let text = TextRenderer::load(&Theme::default().fonts);
    m.access(&l, &text, 11, &mut tree, access::ROOT);
    let slider = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::Slider && n.bounds().is_some())
        .map(|(id, _)| id)
        .last()
        .expect("column 2's volume slider");
    let mut p = access::Published::default();
    p.update(tree);
    let r = p.reveal(slider).expect("out of view");
    assert_eq!(r.row, 2);
    assert_eq!(m.reveal(&l, r.row), Event::Redraw);
    assert_eq!(m.first, 1);
    assert_eq!(m.focus, Focus::Volume(0), "the focus stays");
    let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, 250, 260));
    let left = l.beyond[0].as_ref().expect("column 0 placed");
    assert_eq!(left.rect.right(), l.view.x, "left of the view");
    assert_eq!(m.reveal(&l, 2), Event::None, "already shown");
    assert_eq!(m.reveal(&l, 0), Event::Redraw);
    assert_eq!(m.first, 0);
}

#[test]
fn a_body_that_grew_scrolls_back_on_the_first_press() {
    let five: Vec<Line> = (0..5)
        .map(|i| line(&format!("l{i}"), 10, Some(10), Check::Mute))
        .collect();
    let mut m = Mixer::new(&five, false);
    m.first = 3;
    let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, 4 * COL_W, 300));
    assert_eq!(l.shown, 4);
    let bar = l.bar.expect("a scrollbar");
    assert_eq!(m.press(&l, bar.x + 4, bar.y + 4), Event::Redraw);
    assert_eq!(m.first, 0, "one press moves what shows");
}

#[test]
fn the_advanced_button_takes_no_key_once_its_column_greys() {
    let mut m = Mixer::new(&lines(), true);
    m.focus = Focus::Advanced;
    let l = lay(&m);
    let mut gone = lines();
    gone[0].live = false;
    m.sync(&l, &gone);
    assert_ne!(
        m.focus,
        Focus::Advanced,
        "the focus leaves the greyed button"
    );
    m.focus = Focus::Advanced;
    assert_ne!(m.key(&l, form::Key::Space), Event::Advanced);
    m.set_advanced(false);
    m.sync(&l, &lines());
    m.focus = Focus::Advanced;
    assert_ne!(
        m.key(&l, form::Key::Enter),
        Event::Advanced,
        "no button shows"
    );
}

#[test]
fn a_mono_line_greys_its_balance_at_the_centre() {
    let m = Mixer::new(&lines(), false);
    assert!(!m.columns[2].balance.enabled);
    assert_eq!(m.columns[2].balance.pos, BALANCE_CENTRE);
    assert!(m.columns[2].volume.enabled);
}

#[test]
fn dragging_the_balance_thumb_moves_it() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let thumb = mid(col(&l, 1).balance.thumb);
    assert_eq!(m.press(&l, thumb.0, thumb.1), Event::Redraw);
    let right = *col(&l, 1).balance.ticks.last().unwrap();
    assert_eq!(
        m.motion(&l, right, thumb.1),
        Event::Balance("firefox".into(), 20)
    );
    assert!(m.dragging());
    let _ = m.release();
    assert!(!m.dragging());
}

#[test]
fn a_press_on_the_volume_channel_steps_it() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let t = &col(&l, 0).volume;
    let above = (t.thumb.x + 5, t.thumb.y - 5);
    assert_eq!(
        m.press(&l, above.0, above.1),
        Event::Volume("master".into(), 15)
    );
    assert_eq!(m.focus, Focus::Volume(0));
}

#[test]
fn the_check_flips_on_release() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let (x, y) = mid(col(&l, 1).check);
    assert_eq!(m.press(&l, x, y), Event::Redraw);
    assert_eq!(m.release(), Event::Check("firefox".into(), true));
}

#[test]
fn select_is_one_of_many() {
    let rec = vec![
        Line {
            checked: true,
            ..line("mic", 10, Some(10), Check::Select)
        },
        line("line-in", 10, Some(10), Check::Select),
    ];
    let mut m = Mixer::new(&rec, false);
    m.focus = Focus::Check(0);
    let l = lay(&m);
    assert_eq!(m.key(&l, form::Key::Space), Event::Redraw, "a pick stays");
    m.focus = Focus::Check(1);
    assert_eq!(
        m.key(&l, form::Key::Space),
        Event::Check("line-in".into(), true)
    );
    assert!(!m.columns[0].checked && m.columns[1].checked);
}

#[test]
fn keys_move_the_focused_trackbars() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    assert_eq!(m.key(&l, form::Key::Up), Event::Volume("master".into(), 15));
    assert_eq!(
        m.key(&l, form::Key::Home),
        Event::Volume("master".into(), 60)
    );
    assert_eq!(
        m.key(&l, form::Key::PageDown),
        Event::Volume("master".into(), 48),
        "a page is a fifth"
    );
    m.focus = Focus::Balance(1);
    assert_eq!(
        m.key(&l, form::Key::Left),
        Event::Balance("firefox".into(), 4)
    );
    assert_eq!(
        m.key(&l, form::Key::End),
        Event::Balance("firefox".into(), 20)
    );
}

#[test]
fn tab_walks_balance_volume_check_and_skips_a_greyed_balance() {
    let mut m = Mixer::new(&lines(), true);
    let l = lay(&m);
    m.focus = Focus::Balance(0);
    let mut seen = vec![m.focus];
    for _ in 0..8 {
        m.key(&l, form::Key::Tab { back: false });
        seen.push(m.focus);
    }
    assert_eq!(
        seen,
        [
            Focus::Balance(0),
            Focus::Volume(0),
            Focus::Check(0),
            Focus::Advanced,
            Focus::Balance(1),
            Focus::Volume(1),
            Focus::Check(1),
            Focus::Volume(2),
            Focus::Check(2),
        ]
    );
}

#[test]
fn the_advanced_button_presses_on_release_and_on_space() {
    let mut m = Mixer::new(&lines(), true);
    let l = lay(&m);
    let (x, y) = mid(l.advanced.unwrap());
    assert_eq!(m.press(&l, x, y), Event::Redraw);
    assert_eq!(m.release(), Event::Advanced);
    assert_eq!(m.key(&l, form::Key::Space), Event::Advanced);
}

#[test]
fn the_wheel_steps_the_column_under_it() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let (x, y) = mid(col(&l, 1).rect);
    assert_eq!(
        m.scroll(&l, x, y, WHEEL_ROWS),
        Event::Volume("firefox".into(), 15)
    );
    assert_eq!(m.scroll(&l, x, y, 1), Event::None);
    assert_eq!(
        m.scroll(&l, x, y, 2),
        Event::Volume("firefox".into(), 14),
        "a notch in two parts"
    );
}

#[test]
fn the_rows_of_a_notch_stay_with_their_column() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let (firefox, mpv) = (mid(col(&l, 1).rect), mid(col(&l, 2).rect));
    let turn = |m: &mut Mixer, (x, y), rows| m.scroll(&l, x, y, rows);
    assert_eq!(turn(&mut m, firefox, 2), Event::None);
    assert_eq!(turn(&mut m, mpv, 1), Event::None, "another column");
    assert_eq!(turn(&mut m, mpv, 1), Event::None);
    assert_eq!(turn(&mut m, mpv, 1), Event::Volume("mpv".into(), 7));

    assert_eq!(turn(&mut m, firefox, 2), Event::None);
    let mut moved = lines();
    moved.swap(1, 2);
    m.sync(&l, &moved);
    assert_eq!(turn(&mut m, firefox, 1), Event::None, "mpv stands there");
    assert_eq!(turn(&mut m, mpv, 2), Event::None);
    m.sync(&l, &lines());
    assert_eq!(
        turn(&mut m, firefox, 1),
        Event::Volume("firefox".into(), 15),
        "the rows moved with firefox"
    );
}

#[test]
fn sync_keeps_the_focus_and_a_held_thumb_by_key() {
    let mut m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let thumb = mid(col(&l, 1).volume.thumb);
    m.press(&l, thumb.0, thumb.1);
    let top = col(&l, 1).volume.ticks[20];
    m.motion(&l, thumb.0, top);
    let mut moved = lines();
    moved.swap(1, 2);
    moved[2].volume = 3;
    let l2 = lay(&m);
    m.sync(&l2, &moved);
    assert_eq!(m.focus, Focus::Volume(2), "the focus follows firefox");
    assert_eq!(m.columns[2].volume.pos, 20, "the held thumb stays put");
    assert!(m.dragging());
    m.sync(&l2, &moved[..2]);
    assert_eq!(
        m.focus,
        Focus::Volume(0),
        "a line that left gives up the focus"
    );
    assert!(!m.dragging());
}

#[test]
fn a_greyed_column_takes_nothing() {
    let mut ls = lines();
    ls[0].live = false;
    let mut m = Mixer::new(&ls, false);
    let l = lay(&m);
    let (x, y) = mid(col(&l, 0).volume.thumb);
    assert_eq!(m.press(&l, x, y), Event::None);
    let (x, y) = mid(col(&l, 0).check);
    m.press(&l, x, y);
    assert_eq!(m.release(), Event::None);
    assert!(!m.columns[0].balance.enabled);
}

#[test]
fn an_empty_mixer_takes_every_key_and_the_pointer() {
    let mut m = Mixer::new(&[], true);
    let l = lay(&m);
    use form::Key as K;
    for k in [
        K::Up,
        K::Down,
        K::Left,
        K::Right,
        K::PageUp,
        K::PageDown,
        K::Home,
        K::End,
        K::Space,
        K::Enter,
        K::Tab { back: false },
        K::Tab { back: true },
    ] {
        assert!(
            matches!(m.key(&l, k.clone()), Event::None | Event::Redraw),
            "{k:?} acts on nothing"
        );
    }
    m.focus = Focus::Advanced;
    assert_eq!(m.key(&l, K::Space), Event::None, "no column, no button");
    let (x, y) = mid(l.body);
    assert_eq!(m.press(&l, x, y), Event::None);
    assert_eq!(m.motion(&l, x, y + 5), Event::None);
    assert_eq!(m.release(), Event::None);
    assert_eq!(m.scroll(&l, x, y, WHEEL_ROWS), Event::None);
    let mut tree = Tree::window("Volume Control", (l.body.width, l.body.height));
    let text = TextRenderer::load(&Theme::default().fonts);
    assert_eq!(
        m.access(&l, &text, 11, &mut tree, access::ROOT),
        access::ROOT
    );
    let mut full = Mixer::new(&lines(), true);
    full.focus = Focus::Advanced;
    full.sync(&l, &[]);
    assert_eq!(
        full.focus,
        Focus::Volume(0),
        "the button left with its column"
    );
}

#[test]
fn balance_positions_map_to_minus_one_through_one() {
    assert_eq!(balance_pos(0.0), 10);
    assert_eq!(balance_pos(-1.0), 0);
    assert_eq!(balance_pos(0.5), 15);
    assert_eq!(balance_of(0), -1.0);
    assert_eq!(balance_of(10), 0.0);
    assert_eq!(balance_of(20), 1.0);
}

fn drawn(theme: &Theme, m: &Mixer) -> (Canvas, Layout) {
    drawn_at(theme, m, 1)
}

fn drawn_at(theme: &Theme, m: &Mixer, s: i32) -> (Canvas, Layout) {
    let (w, h) = m.size(theme);
    let l = lay_in(m, theme, Rect::new(0, 0, w, h));
    let text = TextRenderer::load(&theme.fonts);
    let mut c = Canvas::with_scale(w as u32, h as u32, s);
    draw(&mut c, theme, &text, m, &l);
    (c, l)
}

fn inked(c: &Canvas, r: Rect, ink: u32) -> usize {
    (r.x..r.right())
        .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) == ink)
        .count()
}

/// At 150% and 200% the columns, their text rows, the channels, the check box and the Advanced
/// button grow with the text, and the thumbs and the speakers by their whole multiple; the slots
/// keep their size, and every label is inked inside its grown row.
#[test]
fn a_grown_text_size_grows_the_columns_and_keeps_the_glyphs() {
    for (pct, px) in [(150, 17), (200, 22)] {
        let u = TextUnits::new(px, 11);
        let theme = Theme::default().with_text_size(pct);
        assert_eq!(theme.text, u);
        let m = Mixer::new(&lines(), true);
        let (w, h) = m.size(&theme);
        assert_eq!(w, u.len(DEVICE_W) + 2 * (SLOT + u.len(100)), "{pct}%");
        let body_h = u.len(TRACK_Y) + u.len(TRACK_H) + u.len(CHECK_GAP) + u.len(ROW_H);
        assert_eq!(h, body_h + u.len(BOTTOM) + u.len(ADVANCED_ROW), "{pct}%");
        assert_eq!(min_width(&theme), u.len(MIN_W), "{pct}%");
        let (c, l) = drawn(&theme, &m);
        let d = col(&l, 0);
        assert_eq!(
            d.title,
            Rect::new(
                u.len(PAD),
                u.len(TITLE_Y),
                u.len(DEVICE_W) - 2 * u.len(PAD),
                u.len(ROW_H)
            ),
            "{pct}%"
        );
        assert_eq!(d.volume.bounds.height, u.len(TRACK_H), "{pct}%");
        assert_eq!(
            d.volume.thumb.width,
            u.small() * crate::metrics::ControlMetrics::CLASSIC.vtrack_thumb,
            "{pct}%"
        );
        assert_eq!(d.balance.channel.width, u.len(BALANCE_W), "{pct}%");
        assert_eq!(d.speakers[0].width, u.small() * SPEAKER, "{pct}%");
        assert_eq!(d.check.width, u.len(13), "{pct}%");
        assert_eq!(
            d.check.y - d.check_label.y,
            (u.len(ROW_H) - d.check.height) / 2,
            "{pct}%: the box centred down its row"
        );
        assert_eq!(col(&l, 1).rect.x, u.len(DEVICE_W) + SLOT, "{pct}%");
        let adv = l.advanced.expect("Advanced on");
        assert_eq!(
            (adv.width, adv.height),
            (u.len(ADVANCED_W), u.len(ADVANCED_H)),
            "{pct}%"
        );
        assert_eq!(
            hit(&m, &l, adv.x + 2, adv.bottom() - 2),
            Hit::Advanced,
            "{pct}%"
        );
        assert_eq!(
            hit(
                &m,
                &l,
                d.check_label.right() - 1,
                d.check_label.bottom() - 1
            ),
            Hit::Check(0),
            "{pct}%"
        );
        let ink = theme.colors.button_text.argb();
        for r in [d.title, d.balance_label, d.volume_label, d.check_label] {
            let around = Rect::new(r.x, r.y - 4, r.width, r.height + 8);
            assert!(inked(&c, r, ink) > 0, "{pct}%: {r:?} holds its label");
            assert_eq!(
                inked(&c, around, ink),
                inked(&c, r, ink),
                "{pct}%: {r:?} holds all of it"
            );
        }
    }
}

#[test]
fn draws_the_labels_trackbars_checks_and_separators() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let m = Mixer::new(&lines(), false);
    let (c, l) = drawn(&theme, &m);
    assert_eq!(c.get(1, 5), cs.button_face.argb(), "the body is the face");
    let etched = |x, y| (c.get(x, y), c.get(x, y + 1));
    let line = (cs.button_shadow.argb(), cs.button_hilight.argb());
    assert_eq!(etched(1, 0), line, "the line along the top");
    let u = col(&l, 0).underline.unwrap();
    assert_eq!(etched(u.x, u.y), line, "the device's title line");
    assert_eq!(
        c.get(u.right() - 1, u.y),
        cs.button_hilight.argb(),
        "turning up at its end"
    );
    let t = l.title_line.unwrap();
    assert_eq!(etched(t.x, t.y), line, "the programs' title line");
    assert_eq!(etched(t.right() - 1, t.y), line);
    for i in 0..3 {
        let cl = col(&l, i);
        let text = cs.button_text.argb();
        assert!(inked(&c, cl.title, text) > 0, "column {i} title");
        assert!(inked(&c, cl.volume_label, text) > 0, "column {i} Volume:");
        assert!(
            inked(&c, cl.check_label, text) > 0,
            "column {i} check label"
        );
        assert_eq!(
            c.get(cl.volume.channel.x, cl.volume.channel.y + 2),
            cs.button_shadow.argb(),
            "column {i} volume channel"
        );
        assert_eq!(
            c.get(cl.balance.channel.x + 2, cl.balance.channel.y),
            cs.button_shadow.argb(),
            "column {i} balance channel"
        );
        assert_eq!(
            c.get(cl.check.x + 2, cl.check.y + 2),
            cs.window.argb(),
            "column {i} check box well"
        );
    }
    let s = col(&l, 1).separator.unwrap();
    assert_eq!(c.get(s.x, s.y + 50), cs.button_shadow.argb());
    assert_eq!(c.get(s.x + 1, s.y + 50), cs.button_hilight.argb());
    let mono = col(&l, 2);
    assert_eq!(
        inked(&c, mono.balance_label, cs.button_text.argb()),
        0,
        "a mono line's Balance: is greyed"
    );
    assert!(inked(&c, mono.balance_label, cs.button_shadow.argb()) > 0);
    assert!(
        inked(&c, col(&l, 1).balance_label, cs.button_text.argb()) > 0,
        "a stereo line's Balance: is live"
    );
}

#[test]
fn the_focus_rings_frame_each_part() {
    let m = Mixer::new(&lines(), false);
    let l = lay(&m);
    let c = col(&l, 0);
    assert_eq!(balance_ring(&c.balance), Rect::new(38, 77, 60, 28));
    assert_eq!(volume_ring(&c.volume), Rect::new(48, 129, 45, 91));
    let r = check_ring(c.check_label);
    assert_eq!((r.x, r.y, r.height), (c.check_label.x - 1, 222, 16));
}

#[test]
fn the_focus_ring_shows_once_keys_are_used() {
    let theme = Theme::default();
    let mut m = Mixer::new(&lines(), false);
    m.focus = Focus::Check(1);
    let (c, l) = drawn(&theme, &m);
    let ring = check_ring(col(&l, 1).check_label);
    let ink = theme.colors.button_text.argb();
    let top = |c: &Canvas| {
        (ring.x..ring.right())
            .filter(|&x| c.get(x, ring.y) == ink)
            .count()
    };
    assert_eq!(top(&c), 0);
    m.cues = true;
    let (c, _) = drawn(&theme, &m);
    assert!(top(&c) > 0, "the dotted ring is drawn");
}

/// A 16 px speaker for the tests: its left half dark, its right half
/// light, so a mirrored one shows.
fn speaker() -> Canvas {
    use crate::theme::Color;
    let mut i = Canvas::new(16, 16);
    i.fill_rect(Rect::new(0, 0, 8, 16), Color::rgb(0, 0, 128));
    i.fill_rect(Rect::new(8, 0, 8, 16), Color::rgb(0, 255, 255));
    i
}

#[test]
fn speakers_face_out_from_the_balance_ends_and_fade_with_it() {
    use crate::theme::Color;
    let theme = Theme::default();
    let mut m = Mixer::new(&lines(), false);
    let (c, l) = drawn(&theme, &m);
    let [left, right] = col(&l, 0).speakers;
    let face = theme.colors.button_face.argb();
    assert_eq!(
        inked(&c, left, face) + inked(&c, right, face),
        2 * 16 * 16,
        "no icon, nothing drawn"
    );
    m.speaker = Some(speaker());
    let (c, l) = drawn(&theme, &m);
    let dark = Color::rgb(0, 0, 128).argb();
    let light = Color::rgb(0, 255, 255).argb();
    for i in [0, 1] {
        let [left, right] = col(&l, i).speakers;
        assert_eq!(
            (c.get(left.x, left.y), c.get(left.x + 15, left.y)),
            (light, dark),
            "the left one mirrored"
        );
        assert_eq!(
            (c.get(right.x, right.y), c.get(right.x + 15, right.y)),
            (dark, light)
        );
    }
    let [left, right] = col(&l, 2).speakers;
    for (x, y) in [(left.x, left.y), (right.x + 15, right.y)] {
        assert_ne!(c.get(x, y), dark, "a mono line's speakers fade");
        assert_ne!(c.get(x, y), light, "a mono line's speakers fade");
    }
}

/// Writes target/mixer-preview.png, one body under another: the
/// output device and three programs in Classic, the device's volume
/// at 22 and the rest at the top; the same with Advanced Controls on
/// and the second balance focused; the recording lines with one
/// greyed; then the playback lines in Blue and in Glass; then the
/// programs with their output combos in each look, the first's list open.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_mixer() {
    let mut four = vec![
        line("Master Volume", 22, Some(10), Check::MuteAll),
        line("Wave", 60, Some(10), Check::Mute),
        line("SW Synth", 60, Some(10), Check::Mute),
        line("CD Player", 60, Some(10), Check::Mute),
    ];
    four[0].title = "Master Volume".into();
    let mut plain = Mixer::new(&four, false);
    plain.speaker = Some(speaker());
    let mut focused = Mixer::new(&lines(), true);
    focused.focus = Focus::Balance(1);
    focused.cues = true;
    focused.speaker = Some(speaker());
    let mut rec = vec![
        Line {
            checked: true,
            ..line("Microphone", 12, Some(10), Check::Select)
        },
        line("Line In", 6, Some(14), Check::Select),
        line("Monitor", 0, None, Check::Select),
    ];
    rec[2].live = false;
    let cases = [
        (Theme::default(), plain),
        (Theme::default(), focused),
        (Theme::default(), Mixer::new(&rec, false)),
        (theme_for(Interface::Blue), Mixer::new(&lines(), true)),
        (theme_for(Interface::Glass), Mixer::new(&lines(), true)),
    ];
    let routed = |theme: Theme| {
        let mut m = Mixer::new(&routed_lines(), true);
        let l = drawn(&theme, &m).1;
        let field = col(&l, 1).output.as_ref().unwrap().field;
        m.press(&l, field.x + 4, field.y + 4);
        (theme, m)
    };
    let cases: Vec<(Theme, Mixer)> = cases
        .into_iter()
        .chain([
            routed(Theme::default()),
            routed(theme_for(Interface::Blue)),
            routed(theme_for(Interface::Glass)),
        ])
        .collect();
    let w = cases.iter().map(|(t, m)| m.size(t).0).max().unwrap_or(0);
    let h: i32 = cases.iter().map(|(t, m)| m.size(t).1).sum();
    let mut c = Canvas::new(w as u32, h as u32);
    let mut y = 0;
    for (theme, m) in &cases {
        let (mw, mh) = m.size(theme);
        let text = TextRenderer::load(&theme.fonts);
        let l = layout(m, theme, &text, Rect::new(0, y, mw, mh));
        draw(&mut c, theme, &text, m, &l);
        y += mh;
    }
    crate::raster::write_preview(&c, "mixer-preview.png");
}

fn routed(picked: Option<usize>) -> Option<Route> {
    Some(Route {
        outputs: vec!["Speakers".into(), "Headphones".into()],
        picked,
    })
}

/// The output device and two programs with their output combos, mpv on the headphones.
fn routed_lines() -> Vec<Line> {
    let mut v = lines();
    v[1].output = routed(None);
    v[2].output = routed(Some(1));
    v
}

#[test]
fn with_two_outputs_a_program_column_ends_in_its_output_combo() {
    let m = Mixer::new(&routed_lines(), false);
    assert_eq!(
        m.size(&Theme::default()),
        (345, 225 + 25),
        "the combos' row"
    );
    assert_eq!(
        Mixer::new(&routed_lines(), true).size(&Theme::default()),
        (345, 225 + 25 + 27),
        "the Advanced button under it"
    );
    assert!(m.columns[0].output.is_none(), "the device has none");
    let rows = |i: usize| {
        let c = m.columns[i].output.as_ref().expect("a combo");
        let texts: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
        (texts, c.selected)
    };
    assert_eq!(rows(1), (vec![&default(), "Speakers", "Headphones"], 0));
    assert_eq!(rows(2).1, 2, "mpv plays to Headphones");
    let l = lay(&m);
    let c = col(&l, 1);
    let field = c.output.as_ref().expect("laid out").field;
    assert_eq!(field, Rect::new(144, c.check_label.bottom() + 8, 92, 21));
    assert_eq!(l.body.bottom() - field.bottom(), 5);
    let advanced = lay(&Mixer::new(&routed_lines(), true)).advanced;
    assert_eq!(advanced.map(|r| r.y), Some(c.check_label.bottom() + 8 + 25));

    let mut one = lines();
    one[1].output = Some(Route {
        outputs: vec!["Speakers".into()],
        picked: None,
    });
    let m = Mixer::new(&one, false);
    assert!(m.columns[1].output.is_none(), "one output, nothing to pick");
    assert_eq!(m.size(&Theme::default()).1, 225);
}

#[test]
fn an_output_list_opens_above_its_combo_and_a_row_moves_the_program() {
    let mut m = Mixer::new(&routed_lines(), false);
    let l = lay(&m);
    let field = col(&l, 1).output.as_ref().unwrap().field;
    assert_eq!(m.press(&l, field.x + 10, field.y + 10), Event::Redraw);
    assert_eq!(m.focus, Focus::Output(1));
    assert_eq!(m.release(), Event::None);
    let l = lay(&m);
    let ol = col(&l, 1).output.as_ref().unwrap();
    assert_eq!(ol.list.bottom(), field.y, "the list stands on the field");
    assert_eq!(l.body.intersect(&ol.list), ol.list, "inside the body");
    let row = |i: i32| (ol.list.x + 5, ol.list.y + 1 + i * ol.row_h + ol.row_h / 2);
    let (x, y) = row(2);
    assert_eq!(hit(&m, &l, x, y), Hit::Output(1, combo::Hit::Row(2)));
    assert_eq!(m.press(&l, x, y), Event::Output("firefox".into(), Some(1)));
    assert_eq!(
        m.columns[1].output.as_ref().unwrap().open,
        None,
        "picked, closed"
    );

    // Off the list a press only closes it.
    m.press(&l, field.x + 10, field.y + 10);
    let (x, y) = mid(col(&l, 2).check);
    assert_eq!(m.press(&l, x, y), Event::Redraw);
    assert_eq!(m.release(), Event::None, "the box under it does not flip");
    assert!(!m.columns[2].checked);
}

#[test]
fn keys_pick_on_a_focused_output_combo_and_tab_stops_on_it() {
    let mut m = Mixer::new(&routed_lines(), false);
    let l = lay(&m);
    m.focus = Focus::Check(1);
    m.key(&l, form::Key::Tab { back: false });
    assert_eq!(m.focus, Focus::Output(1), "after the check box");
    assert_eq!(
        m.key(&l, form::Key::Down),
        Event::Output("firefox".into(), Some(0))
    );
    assert_eq!(m.key(&l, form::Key::Drop), Event::Redraw, "the list opens");
    assert_eq!(m.key(&l, form::Key::Up), Event::Redraw);
    assert_eq!(
        m.key(&l, form::Key::Enter),
        Event::Output("firefox".into(), None),
        "Default"
    );
    m.focus = Focus::Output(2);
    m.key(&l, form::Key::Drop);
    assert_eq!(m.key(&l, form::Key::Escape), Event::Redraw);
    assert_eq!(m.columns[2].output.as_ref().unwrap().open, None);
}

#[test]
fn sync_keeps_an_open_output_list_while_its_rows_stay() {
    let mut m = Mixer::new(&routed_lines(), false);
    let l = lay(&m);
    m.focus = Focus::Output(2);
    m.key(&l, form::Key::Drop);
    let mut moved = routed_lines();
    moved[2].output = routed(None);
    m.sync(&l, &moved);
    let c = m.columns[2].output.as_ref().unwrap();
    assert!(c.open.is_some(), "the list stays open");
    assert_eq!(c.selected, 0, "the pick follows the host");
    let mut more = routed_lines();
    more[2].output = Some(Route {
        outputs: vec!["Speakers".into(), "Headphones".into(), "HDMI".into()],
        picked: Some(2),
    });
    m.sync(&l, &more);
    assert_eq!(
        m.columns[2].output.as_ref().unwrap().open,
        None,
        "new rows close it"
    );
    assert_eq!(m.focus, Focus::Output(2));
    m.sync(&l, &lines());
    assert_eq!(m.focus, Focus::Volume(2), "no combo left to focus");
}

#[test]
fn a_reader_finds_each_output_combo_in_its_column() {
    let mut m = Mixer::new(&routed_lines(), false);
    m.focus = Focus::Output(1);
    let l = lay(&m);
    let mut tree = Tree::window("Volume Control", (l.body.width, l.body.height));
    let text = TextRenderer::load(&Theme::default().fonts);
    let focus = m.access(&l, &text, 11, &mut tree, access::ROOT);
    let combos: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::ComboBox)
        .map(|(id, n)| (id, n.label().map(str::to_string)))
        .collect();
    assert_eq!(combos.len(), 2);
    assert!(combos.iter().all(|(_, l)| l.as_deref() == Some("Output")));
    assert_eq!(focus, combos[0].0);
}

use crate::pins::fnv;

/// The routed lines with the second combo focused, then with the first's list open on its
/// last row, in each look at 100% and 200% text.
#[test]
fn the_output_combos_are_pinned_in_each_look() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 200] {
            let theme = theme_for(look).with_text_size(pct);
            let mut m = Mixer::new(&routed_lines(), false);
            m.focus = Focus::Output(2);
            m.cues = true;
            got.push((format!("{look:?}-{pct}-focused"), fnv(&drawn(&theme, &m).0)));
            let l = drawn(&theme, &m).1;
            let field = col(&l, 1).output.as_ref().unwrap().field;
            m.press(&l, field.x + 4, field.y + 4);
            m.key(&l, form::Key::End);
            got.push((format!("{look:?}-{pct}-open"), fnv(&drawn(&theme, &m).0)));
        }
    }
    crate::pins::check("controls/mixer_outputs", &got);
}

/// The smallest rect in `r` holding every pixel that is not `face`, in logical pixels.
fn ink_box(c: &Canvas, r: Rect, face: u32) -> Option<Rect> {
    let (s, dw) = (c.scale(), c.device_size().0 as i32);
    let mut found: Option<(i32, i32, i32, i32)> = None;
    for y in r.y * s..r.bottom() * s {
        for x in r.x * s..r.right() * s {
            if c.pixels[(y * dw + x) as usize] != face {
                let (x0, y0, x1, y1) = found.unwrap_or((x, y, x, y));
                found = Some((x0.min(x), y0.min(y), x1.max(x), y1.max(y)));
            }
        }
    }
    found.map(|(x0, y0, x1, y1)| {
        let (x0, y0) = (x0.div_euclid(s), y0.div_euclid(s));
        Rect::new(x0, y0, x1.div_euclid(s) + 1 - x0, y1.div_euclid(s) + 1 - y0)
    })
}

/// At 200% text each column's check box is laid out at twice its 100% size, draws in that
/// rect left of its label and takes the pointer there, in every look at scale 1 and 2. Glass
/// mutes with buttons, so it draws the Recording view's Select boxes.
#[test]
fn at_200_percent_the_check_boxes_draw_where_they_are_laid_out_and_hit() {
    crate::pins::fonts();
    let mut got = Vec::new();
    let recording: Vec<Line> = ["mic", "line-in", "aux"]
        .map(|k| line(k, 20, Some(10), Check::Select))
        .into();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let theme = theme_for(look).with_text_size(200);
            let shown = match look {
                Interface::Glass => recording.clone(),
                _ => lines(),
            };
            let mut m = Mixer::new(&shown, true);
            m.columns[1].checked = true;
            let (c, l) = drawn_at(&theme, &m, s);
            let side = 2 * theme.look.controls_at_100().check;
            let face = theme.colors.button_face.argb();
            for i in 0..m.columns.len() {
                let cl = col(&l, i);
                assert_eq!(
                    (cl.check.width, cl.check.height),
                    (side, side),
                    "{look:?}@{s} column {i}: the box is twice its 100% side"
                );
                let left_of_label = Rect::new(
                    cl.rect.x,
                    cl.check_label.y - 4,
                    cl.check_label.x - cl.rect.x,
                    cl.check_label.height + 8,
                );
                assert_eq!(
                    ink_box(&c, left_of_label, face),
                    Some(cl.check),
                    "{look:?}@{s} column {i}: the box draws in its rect, clear of its label"
                );
                let r = cl.check;
                for (x, y) in [(r.x, r.y), (r.right() - 1, r.y), (r.x, r.bottom() - 1)] {
                    assert_eq!(
                        hit(&m, &l, x, y),
                        Hit::Check(i),
                        "{look:?}@{s} column {i}: ({x}, {y}) takes the press"
                    );
                }
            }
            got.push((format!("{look:?}@{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/mixer_checks_200", &got);
}

/// Each line's title keeps every descender at 100%, 125%, 150% and 200% text.
#[test]
fn the_titles_keep_their_descenders_at_every_text_size() {
    crate::pins::fonts();
    let mut cut = Vec::new();
    for pct in [100, 125, 150, 200] {
        let theme = Theme::default().with_text_size(pct);
        let m = Mixer::new(&lines(), true);
        let ((), cuts) = crate::pins::clipped_ink(|| {
            drawn(&theme, &m);
        });
        cut.extend(
            cuts.into_iter()
                .filter(|c| c.rows > 0)
                .map(|c| (pct, c.text, c.rows)),
        );
    }
    assert_eq!(cut, Vec::new(), "(text size, line, ink rows cut)");
}

/// A reader's Click reaches every row of an open output combo at the row's own middle in
/// columns that scroll, and a press there picks the row.
#[test]
fn a_readers_click_picks_each_row_of_an_open_output_combo() {
    use crate::access::{Act, Request, Route};
    let text = TextRenderer::load(&Theme::default().fonts);
    for row in 0..3 {
        let mut m = Mixer::new(&routed_lines(), false);
        let (w, h) = (250, 290);
        let l = lay_in(&m, &Theme::default(), Rect::new(0, 0, w, h));
        assert!(l.bar.is_some(), "the columns scroll");
        let field = col(&l, 1).output.as_ref().unwrap().field;
        m.press(&l, field.x + 4, field.y + 4);
        m.release();
        let mut tree = Tree::window("Volume Control", (w, h));
        m.access(&l, &text, 11, &mut tree, access::ROOT);
        let options: Vec<_> = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::ListBoxOption && n.bounds().is_some())
            .map(|(id, n)| (id, n.bounds().unwrap()))
            .collect();
        assert_eq!(options.len(), 3, "the open list's rows");
        let mut p = access::Published::default();
        p.update(tree);
        let (id, b) = options[row];
        let Route::Act(t) = p.route(Request {
            node: id,
            act: Act::Click,
        }) else {
            panic!("row {row}: acted on");
        };
        assert_eq!(t.at, ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0));
        m.press(&l, t.at.0 as i32, t.at.1 as i32);
        m.release();
        let c = m.columns[1].output.as_ref().unwrap();
        assert_eq!((c.selected, c.open), (row, None), "row {row} picked");
    }
}

fn glass_themes() -> [(&'static str, Theme); 2] {
    let dark = crate::glass::Settings {
        mode: crate::glass::Mode::Dark,
        ..Default::default()
    };
    [
        ("light", theme_for(Interface::Glass)),
        (
            "dark",
            crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &dark),
        ),
    ]
}

/// The output device, a program with a long name and a muted one, each with an icon and a level.
fn dressed() -> Mixer {
    let mut lines = lines();
    lines[1].title = "speech-dispatcher-espeak-ng output".into();
    lines[2].checked = true;
    let mut m = Mixer::new(&lines, false);
    for (i, l) in lines.iter().enumerate() {
        let mut icon = Canvas::new(32, 32);
        let colour = crate::theme::Color::rgb(0x30, 0x70 + 0x30 * i as u8, 0xC0);
        icon.fill_rect(Rect::new(4, 4, 24, 24), colour);
        m.icons.insert(l.key.clone(), icon);
        m.levels.insert(l.key.clone(), 0.3 + 0.2 * i as f64);
    }
    m
}

#[test]
fn glass_playback_and_recording_are_pinned_light_and_dark_at_1_and_2() {
    crate::pins::fonts();
    let rec = [
        line("mic", 20, Some(10), Check::Select),
        line("line-in", 40, None, Check::Select),
    ];
    let mut got = Vec::new();
    for (name, theme) in glass_themes() {
        for s in [1, 2] {
            let mut m = dressed();
            got.push((
                format!("{name} {s} playback"),
                fnv(&drawn_at(&theme, &m, s).0),
            ));
            m.focus = Focus::Check(1);
            m.cues = true;
            m.ptr.motion(Some(Part::Check(2)));
            got.push((
                format!("{name} {s} focused"),
                fnv(&drawn_at(&theme, &m, s).0),
            ));
            let r = Mixer::new(&rec, true);
            got.push((
                format!("{name} {s} recording"),
                fnv(&drawn_at(&theme, &r, s).0),
            ));
        }
    }
    crate::pins::check("controls/mixer_glass", &got);
}

#[test]
fn glass_groups_the_device_apart_from_the_programs() {
    for (name, theme) in glass_themes() {
        let m = dressed();
        let (w, h) = m.size(&theme);
        let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
        let titles: Vec<&str> = l.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Device", "Applications"], "{name}");
        let holds = |g: &Group, i: usize| {
            let r = col(&l, i).rect;
            g.frame.x < r.x && r.right() < g.frame.right()
        };
        assert!(holds(&l.groups[0], 0), "{name}: the device's group");
        assert!(
            holds(&l.groups[1], 1) && holds(&l.groups[1], 2),
            "{name}: the programs'"
        );
        assert!(
            l.groups[0].frame.right() < l.groups[1].frame.x,
            "{name}: apart"
        );
        assert!(
            l.title_line.is_none() && l.columns.iter().flatten().all(|c| c.separator.is_none())
        );
        for i in 0..3 {
            let c = col(&l, i);
            let (meter, track) = (c.meter.expect("a meter"), c.volume.bounds);
            assert!(
                meter.x >= track.right(),
                "{name} {i}: the meter is right of the trackbar"
            );
            assert_eq!(
                meter.height, c.volume.channel.height,
                "{name} {i}: as tall as the channel"
            );
            assert!(c.button, "{name} {i}: mute is a button");
            assert!(
                c.icon.unwrap().bottom() <= c.title.y,
                "{name} {i}: icon over the title"
            );
        }
    }
    let l = lay(&Mixer::new(&lines(), false));
    assert!(
        l.groups.is_empty() && col(&l, 0).meter.is_none(),
        "Classic keeps its columns"
    );
    assert!(!col(&l, 0).button);
}

#[test]
fn glass_mute_button_flips_its_line() {
    let theme = theme_for(Interface::Glass);
    let mut m = Mixer::new(&lines(), false);
    let (w, h) = m.size(&theme);
    let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
    let (x, y) = mid(col(&l, 1).check);
    assert_eq!(hit(&m, &l, x, y), Hit::Check(1));
    m.press(&l, x, y);
    assert_eq!(m.release(), Event::Check("firefox".into(), true));
}

#[test]
fn at_200_percent_the_glass_mute_buttons_speaker_grows_with_the_button() {
    crate::pins::fonts();
    let m = Mixer::new(&lines(), false);
    let glyph = |theme: &Theme| {
        let (c, l) = drawn(theme, &m);
        let b = col(&l, 1);
        assert!(b.button, "Glass mutes with a button");
        dark_box(&c, b.check.inset(4)).expect("the speaker is inked")
    };
    let glass = theme_for(Interface::Glass);
    let (one, two) = (glyph(&glass), glyph(&glass.with_text_size(200)));
    assert!(
        two.width >= 2 * one.width - 2 && two.height >= 2 * one.height - 2,
        "the speaker at 200% is {two:?}, twice its 100% {one:?}"
    );
}

/// A Glass column's icon is 32 px at 100% text and 64 px at 200%, centred over its title.
#[test]
fn at_200_percent_the_glass_column_icons_grow_with_the_text() {
    const EXPECTED: [(u32, i32); 2] = [(100, 32), (200, 64)];
    let m = dressed();
    for (pct, side) in EXPECTED {
        let theme = theme_for(Interface::Glass).with_text_size(pct);
        assert_eq!(icon_px(theme.text), side, "{pct}%");
        let (w, h) = m.size(&theme);
        let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
        for i in 0..3 {
            let c = col(&l, i);
            let icon = c.icon.expect("an icon");
            assert_eq!((icon.width, icon.height), (side, side), "{pct}% {i}");
            assert_eq!(icon.x + side / 2, c.rect.x + c.rect.width / 2, "{pct}% {i}");
            assert!(icon.bottom() <= c.title.y, "{pct}% {i}: over the title");
        }
    }
}

#[test]
fn at_200_percent_the_balance_speakers_double_with_the_thumb() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for (pct, k) in [(100, 1), (200, 2)] {
            let theme = theme_for(i).with_text_size(pct);
            assert_eq!(speaker_px(theme.text), k * SPEAKER, "{i:?} {pct}%");
            let m = dressed();
            let (w, h) = m.size(&theme);
            let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
            let c = col(&l, 0);
            let [left, right] = c.speakers;
            let edge = k * SPEAKER;
            assert_eq!((left.width, left.height), (edge, edge), "{i:?} {pct}%");
            assert_eq!((right.width, right.height), (edge, edge), "{i:?} {pct}%");
            assert_eq!(
                c.balance.channel.x - left.right(),
                k * SPEAKER_GAP,
                "{i:?} {pct}%"
            );
            assert_eq!(
                right.x - c.balance.channel.right(),
                k * SPEAKER_GAP,
                "{i:?} {pct}%"
            );
        }
    }
}

#[test]
fn glass_wraps_a_long_title_on_two_rows_and_tips_it_whole_once_cut() {
    let theme = theme_for(Interface::Glass);
    let text = TextRenderer::load(&theme.fonts);
    let mut m = dressed();
    m.columns[2].title = "A program whose name runs on and on past two rows".into();
    let (w, h) = m.size(&theme);
    let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
    let px = theme.fonts.size_px;
    let (rows, cut) = title_lines(&text, "Firefox Web Browser", col(&l, 1).title.width, px);
    assert_eq!((rows.len(), cut), (2, false), "two words a row: {rows:?}");
    let at = |i: usize| mid(col(&l, i).title);
    let (x, y) = at(2);
    let tip = cut_title(&m, &theme, &text, &l, x, y);
    assert_eq!(tip, Some((2, m.columns[2].title.clone())));
    let (x, y) = at(0);
    assert_eq!(
        cut_title(&m, &theme, &text, &l, x, y),
        None,
        "a short title is whole"
    );
}

/// Two programs whose names share a start past the column's width.
fn twins() -> Mixer {
    let mut lines = lines();
    lines[1].title = "speech-dispatcher-dummy".into();
    lines[2].title = "speech-dispatcher-espeak-ng".into();
    Mixer::new(&lines, false)
}

/// Column `i`'s title row as drawn, its pixels from the row's left edge.
fn title_pixels(c: &Canvas, l: &Layout, i: usize) -> Vec<u32> {
    let r = col(l, i).title;
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| c.get(x, y)))
        .collect()
}

#[test]
fn one_row_titles_that_would_cut_the_same_are_cut_in_the_middle_and_tipped_whole() {
    let m = twins();
    for look in [Interface::Classic, Interface::Blue] {
        let theme = theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let (c, l) = drawn(&theme, &m);
        assert_ne!(
            title_pixels(&c, &l, 1),
            title_pixels(&c, &l, 2),
            "{look:?}: the two names read apart"
        );
        let (x, y) = mid(col(&l, 2).title);
        assert_eq!(
            cut_title(&m, &theme, &text, &l, x, y),
            Some((2, m.columns[2].title.clone())),
            "{look:?}: the cut title tips whole"
        );
        let (x, y) = mid(col(&l, 0).title);
        assert_eq!(
            cut_title(&m, &theme, &text, &l, x, y),
            None,
            "{look:?}: a short title is whole"
        );
    }
}

#[test]
fn a_title_keeps_its_cut_as_its_twin_scrolls_out_of_view() {
    let mut m = twins();
    for look in [Interface::Classic, Interface::Blue] {
        let theme = theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let title = |m: &Mixer| {
            let l = layout(m, &theme, &text, Rect::new(0, 0, 250, 260));
            let mut c = Canvas::new(250, 260);
            draw(&mut c, &theme, &text, m, &l);
            (title_pixels(&c, &l, 1), l)
        };
        m.first = 1;
        let (both, l) = title(&m);
        assert!(l.columns[2].is_some(), "{look:?}: espeak-ng shown");
        m.first = 0;
        let (alone, l) = title(&m);
        assert!(l.columns[2].is_none(), "{look:?}: espeak-ng scrolled out");
        assert_eq!(
            alone, both,
            "{look:?}: dummy is cut as it is beside espeak-ng"
        );
    }
}

/// [`twins`], with the second's whole title in its tip, in Classic and Blue at scale 1 and 2.
#[test]
fn one_row_titles_cut_apart_and_their_tip_are_pinned() {
    crate::pins::fonts();
    let m = twins();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue] {
        let theme = theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        for s in [1, 2] {
            let (mut c, l) = drawn_at(&theme, &m, s);
            let at = mid(col(&l, 2).title);
            let (_, full) = cut_title(&m, &theme, &text, &l, at.0, at.1).expect("cut");
            c.report_tip(crate::raster::ReportedTip { text: full, at });
            form::draw_tip(&mut c, &text, &theme).expect("the tip is drawn");
            got.push((format!("{look:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/mixer_title_tip", &got);
}

#[test]
fn glass_access_names_the_sliders_reads_the_meters_and_mute_is_a_toggle_button() {
    let theme = theme_for(Interface::Glass);
    let text = TextRenderer::load(&theme.fonts);
    let m = dressed();
    let (w, h) = m.size(&theme);
    let l = lay_in(&m, &theme, Rect::new(0, 0, w, h));
    let mut tree = Tree::window("Volume Control", (w, h));
    m.access(&l, &text, 11, &mut tree, access::ROOT);
    let view = Tree::id_of(access::ROOT, "columns");
    let node = |key: &str, part: &str| {
        let g = Tree::id_of(view, ("column", key));
        tree.get(Tree::id_of(g, part))
            .unwrap_or_else(|| panic!("{key} {part}"))
    };
    for (key, slider) in [("firefox", "balance"), ("firefox", "volume")] {
        let n = node(key, slider);
        assert_eq!(n.role(), Role::Slider);
        let name = if slider == "balance" {
            "Balance:"
        } else {
            "Volume:"
        };
        assert_eq!(n.label(), Some(name), "named without a drawn label");
    }
    let g = Tree::id_of(view, ("column", "firefox"));
    for key in ["balance-label", "volume-label"] {
        assert!(tree.get(Tree::id_of(g, key)).is_none(), "no {key} node");
    }
    let meter = node("firefox", "peak");
    assert_eq!(
        (meter.role(), meter.numeric_value(), meter.is_disabled()),
        (Role::Meter, Some(50.0), false)
    );
    assert!(
        node("mpv", "peak").is_disabled(),
        "a muted line's meter greys"
    );
    let mute = node("mpv", "check");
    assert_eq!(mute.role(), Role::Button);
    assert_eq!(mute.label(), Some("Mute"));
    assert_eq!(mute.toggled(), Some(accesskit::Toggled::True));
    assert_eq!(
        node("firefox", "check").toggled(),
        Some(accesskit::Toggled::False)
    );
}

#[test]
fn accented_capitals_keep_their_ink_in_the_column_titles() {
    let mut lines = lines();
    for (l, title) in lines.iter_mut().zip(["Ünnepi Őr", "Őszi Ária", "Éva Ő"]) {
        l.title = title.into();
    }
    lines[2].live = false;
    let m = Mixer::new(&lines, true);
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass].map(|i| (i, theme_for(i)));
    let got = crate::pins::keeps_tall_ink(&looks, |theme, s| drawn_at(theme, &m, s).0);
    crate::pins::check("controls/mixer_accents", &got);
}
