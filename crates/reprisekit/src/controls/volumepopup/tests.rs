use super::layout::bar_parts;
use super::*;
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{ScrollHit, scrollbar_parts};
use crate::controls::{combo, form, peakmeter};
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::look::widgets::MediaGlyph;
use crate::metrics::ControlMetrics;
use crate::pointer::{Interaction, WHEEL_ROWS};
use crate::raster::{Canvas, Rect};
use crate::taskbar::Edge;
use crate::testink::dark_box;
use crate::text::TextRenderer;
use crate::theme::Theme;
use crate::trackbar;
use accesskit::{NodeId, Role};
use std::time::{Duration, Instant};

fn app(key: &str, pos: usize) -> AppLevel {
    AppLevel {
        key: key.into(),
        label: key.into(),
        icon: None,
        pos,
        mute: false,
        output: None,
    }
}

fn mix(apps: &[AppLevel]) -> Mix {
    Mix {
        master: Level {
            pos: 10,
            mute: false,
            live: true,
            icon: None,
        },
        outputs: vec!["Speakers".into(), "Headphones".into()],
        output: Some(0),
        inputs: vec!["Microphone".into()],
        input: Some(0),
        apps: apps.to_vec(),
        playing: None,
        boost: false,
        metered: false,
    }
}

fn master(pos: usize, mute: bool, live: bool) -> Mix {
    Mix {
        master: Level {
            pos,
            mute,
            live,
            icon: None,
        },
        ..Default::default()
    }
}

fn lay_with(vp: &VolumePopup, theme: &Theme, anchor: (i32, i32)) -> Layout {
    let text = TextRenderer::load(&theme.fonts);
    layout(
        vp,
        theme,
        &text,
        anchor,
        Edge::Bottom,
        Rect::new(0, 0, 1920, 1080),
    )
}

fn lay(vp: &VolumePopup) -> Layout {
    lay_with(vp, &Theme::default(), (960, 1052))
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn col(l: &Layout, i: usize) -> &ColumnLayout {
    l.columns[i].as_ref().expect("column shown")
}

#[test]
fn a_readers_focus_moves_to_a_slider_or_mute_without_acting() {
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 16)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).track.bounds);
    let pos = vp.columns[1].volume.pos;
    assert_eq!(vp.focus_at(&l, x, y), Event::Redraw);
    assert_eq!(vp.focus, Focus::Thumb(1));
    assert_eq!(vp.columns[1].volume.pos, pos, "the thumb stays");
    let (x, y) = mid(col(&l, 0).mute);
    assert_eq!(vp.focus_at(&l, x, y), Event::Redraw);
    assert_eq!(vp.focus, Focus::Mute(0));
    assert!(!vp.columns[0].mute, "nothing is muted");
    assert_eq!(vp.focus_at(&l, x, y), Event::None);
}

#[test]
fn a_readers_focus_shows_the_focus_ring() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    assert!(!vp.cues, "opened with the pointer");
    let (x, y) = mid(col(&l, 0).track.bounds);
    assert_eq!(vp.focus, Focus::Thumb(0));
    assert_eq!(vp.focus_at(&l, x, y), Event::Redraw, "the ring comes out");
    assert!(vp.cues);
    assert_eq!(vp.focus_at(&l, x, y), Event::None);
}

#[test]
fn the_panel_stays_inside_the_bounds() {
    let vp = VolumePopup::new(&mix(&[]));
    let theme = Theme::default();
    assert_eq!(lay_with(&vp, &theme, (1915, 1052)).panel.right(), 1920);
    assert_eq!(lay_with(&vp, &theme, (2, 1052)).panel.x, 0);
    assert_eq!(lay_with(&vp, &theme, (960, 100)).panel.y, 0);
}

#[test]
fn from_a_top_bar_the_panel_hangs_under_the_anchor() {
    let vp = VolumePopup::new(&mix(&[]));
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let screen = Rect::new(0, 0, 1920, 1080);
    let l = layout(&vp, &theme, &text, (960, 28), Edge::Top, screen);
    assert_eq!(l.panel, Rect::new(843, 28, 234, 362));
    assert_eq!(col(&l, 0).rect, Rect::new(912, 110, 96, 247));
    let low = layout(&vp, &theme, &text, (960, 1000), Edge::Top, screen);
    assert_eq!(low.panel.bottom(), 1080, "kept inside the bounds");
}

#[test]
fn master_and_six_programs_fit_740_px() {
    let apps: Vec<_> = (0..6).map(|i| app(&format!("p{i}"), 10)).collect();
    let vp = VolumePopup::new(&one_output(&apps));
    let l = lay(&vp);
    assert_eq!(l.panel, Rect::new(590, 690, 740, 362));
    assert_eq!(col(&l, 6).rect.right(), l.panel.right() - 12);
    assert_eq!(l.bar, None, "six fit without a scrollbar");
}

#[test]
fn a_column_stacks_icon_name_level_trackbar_and_speaker() {
    let mut a = app("firefox", 16);
    a.icon = Some(Canvas::new(32, 32));
    let vp = VolumePopup::new(&one_output(&[a]));
    let l = lay(&vp);
    let c = col(&l, 1);
    let x = c.rect.x;
    assert_eq!(c.icon, Some(Rect::new(x + 32, 772, 32, 32)));
    assert_eq!(c.label, Rect::new(x, 810, 96, 13));
    assert_eq!(c.level, Rect::new(x, 824, 96, 13));
    assert_eq!(c.track.bounds, Rect::new(x + 30, 845, 35, 140));
    assert_eq!(
        (c.track.thumb.width, c.track.thumb.height),
        (25, 15),
        "a thumb 4 px wider than the look's and 15 tall"
    );
    assert!(c.track.ticks.len() == STEPS && !c.track.ticked, "no ticks");
    assert_eq!(c.mute, Rect::new(x + 33, 993, 30, 26));
    assert_eq!(
        l.panel.bottom() - c.mute.bottom(),
        12 + LINK_GAP + ROW_H,
        "the link's row under the speaker"
    );
    assert_eq!(col(&l, 0).icon, None, "master without an icon has none");
}

#[test]
fn the_thumb_stays_on_the_channel_at_either_end() {
    let mut vp = VolumePopup::new(&mix(&[]));
    for pos in [0, STEPS - 1] {
        vp.columns[0].volume.set(pos);
        let t = col(&lay(&vp), 0).track.clone();
        assert!(
            t.thumb.y >= t.channel.y && t.thumb.bottom() <= t.channel.bottom(),
            "position {pos}: {:?} inside {:?}",
            t.thumb,
            t.channel
        );
    }
}

#[test]
fn past_six_programs_a_scrollbar_runs_under_them() {
    let apps: Vec<_> = (0..7).map(|i| app(&format!("p{i}"), 10)).collect();
    let vp = VolumePopup::new(&one_output(&apps));
    let l = lay(&vp);
    assert_eq!(l.panel, Rect::new(590, 666, 740, 386));
    assert_eq!(l.bar, Some(Rect::new(712, 748 + 247 + 8, 606, 16)));
    assert!(l.columns[1..=6].iter().all(Option::is_some));
    assert!(l.columns[7..].iter().all(Option::is_none));
}

#[test]
fn on_a_screen_too_narrow_for_six_programs_the_panel_shows_those_that_fit() {
    let apps: Vec<_> = (0..4).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut m = with_track(&apps, track(true));
    m.outputs = vec!["Speakers of a rather long name".into(), "Headset".into()];
    m.metered = true;
    let mut vp = VolumePopup::new(&m);
    let on = |vp: &VolumePopup, percent, width| {
        let theme = Theme::default().with_form_text(percent);
        let text = TextRenderer::load(&theme.fonts);
        let screen = Rect::new(0, 0, width, 1080);
        layout(vp, &theme, &text, (width - 20, 1052), Edge::Bottom, screen)
    };
    for (percent, width, fits, col_w) in [
        (100, 200, 1, 81),
        (100, 240, 1, 96),
        (100, 440, 3, 96),
        (100, 1920, 6, 96),
        (200, 200, 1, 63),
        (200, 1920, 6, 192),
    ] {
        let l = on(&vp, percent, width);
        let margin = 12 * percent as i32 / 100;
        assert_eq!(l.fits, fits, "programs on a {width} px screen");
        assert_eq!(l.columns.iter().flatten().count(), 1 + fits.min(4));
        assert_eq!(l.bar.is_some(), fits < 4);
        let st = l.strip.as_ref().expect("a strip");
        let inside = Rect::new(l.panel.x + margin, 0, l.panel.width - 2 * margin, 1080);
        assert!(l.panel.x >= 0 && l.panel.right() <= width, "{:?}", l.panel);
        let mut parts = vec![l.output_label, l.output.field, l.input.field, l.settings];
        parts.extend([st.title, st.buttons[0], st.buttons[2]]);
        parts.extend(l.bar);
        for c in l.columns.iter().flatten() {
            assert_eq!(c.rect.width, col_w);
            parts.extend([c.rect, c.track.bounds, c.meter.expect("a meter"), c.mute]);
            parts.extend(c.output.as_ref().map(|o| o.field));
        }
        for r in parts {
            assert!(
                r.width > 0 && r.x >= inside.x && r.right() <= inside.right(),
                "{r:?} inside {inside:?} on a {width} px screen at {percent}%"
            );
        }
    }
    let shown = |l: &Layout| -> Vec<usize> { (0..5).filter(|&i| l.columns[i].is_some()).collect() };
    let l = on(&vp, 100, 200);
    let (x, y) = mid(l.bar.expect("a scrollbar"));
    assert_eq!(vp.scroll(&l, x, y, 9 * WHEEL_ROWS), Event::Redraw);
    let l = on(&vp, 100, 200);
    assert_eq!(shown(&l), [0, 4], "the wheel reaches the last program");
    let l = on(&vp, 100, 440);
    assert_eq!(shown(&l), [0, 2, 3, 4], "a wider screen fills its row");
    let (x, y) = mid(l.bar.expect("a scrollbar"));
    assert_eq!(vp.scroll(&l, x, y, -WHEEL_ROWS), Event::Redraw);
    assert_eq!(shown(&on(&vp, 100, 440)), [0, 1, 2, 3], "one notch back");
    vp.first = 3;
    assert_eq!(shown(&on(&vp, 100, 1920)), [0, 1, 2, 3, 4]);
    assert_eq!(vp.shown().count(), 5, "and every one is metered");
}

#[test]
fn the_combos_take_their_widest_device_name_between_150_and_360() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let dialog = text.dialog(crate::text::DialogFont::ShellDlg);
    let field = |name: &str| {
        let mut m = mix(&[]);
        m.outputs = vec![name.into()];
        lay(&VolumePopup::new(&m)).output.field.width
    };
    assert_eq!(field("Speakers"), 150, "short names");
    let mid = "Built-in Audio Analog Stereo Speakers";
    let want = dialog.measure(mid, false, theme.fonts.size_px) + 12 + theme.controls().combo_drop;
    assert!(want > 150 && want < 360, "{want}");
    assert_eq!(field(mid), want);
    assert_eq!(
        field(&"Long ".repeat(30)),
        360,
        "a longer one ends in an ellipsis"
    );
}

#[test]
fn master_alone_centres_under_the_combos() {
    let l = lay(&VolumePopup::new(&mix(&[])));
    let c = col(&l, 0).rect;
    let (left, right) = (c.x - l.panel.x, l.panel.right() - c.right());
    assert!(
        (left - right).abs() <= 1,
        "{left} and {right} px either side"
    );
}

#[test]
fn the_combos_sit_right_of_the_widest_label() {
    let vp = VolumePopup::new(&mix(&[]));
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let l = lay(&vp);
    let px = theme.fonts.size_px;
    let label_w = text
        .measure(&output(), false, px)
        .max(text.measure(&input(), false, px))
        .max(52);
    assert_eq!(
        l.output.field,
        Rect::new(843 + 12 + label_w + 8, 702, 150, 21)
    );
    assert_eq!(l.input.field.y, 729);
    assert_eq!(l.separator, Rect::new(855, 760, 210, 2));
}

#[test]
fn a_device_list_has_list_rows() {
    let vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let rows = ControlMetrics::CLASSIC.list_row;
    assert_eq!(l.output.row_h, rows);
    assert_eq!(l.output.list.height, 2 * rows + 2, "two outputs");
}

#[test]
fn sync_keeps_a_program_by_key_and_drops_one_that_left() {
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 16), app("mpv", 8)]));
    let l = lay(&vp);
    vp.focus = Focus::Mute(2);
    vp.sync(&l, &mix(&[app("mpv", 9), app("vlc", 4)]));
    assert_eq!(vp.columns.len(), 3);
    assert_eq!(vp.columns[1].key.as_deref(), Some("mpv"));
    assert_eq!(vp.columns[1].volume.pos, 9);
    assert_eq!(
        vp.focus,
        Focus::Mute(1),
        "focus follows mpv to its new place"
    );
    vp.focus = Focus::Thumb(2);
    let l = lay(&vp);
    vp.sync(&l, &mix(&[app("mpv", 9)]));
    assert_eq!(vp.focus, Focus::Thumb(0), "vlc left: focus goes to master");
}

#[test]
fn sync_carries_a_held_thumb_and_ends_a_drag_on_a_program_that_left() {
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 16), app("mpv", 8)]));
    vp.ptr.press(Some(Part::Thumb(2)), true);
    vp.columns[2].volume.set(12);
    let l = lay(&vp);
    vp.sync(&l, &mix(&[app("mpv", 3)]));
    assert_eq!(vp.ptr.held(), Some(Part::Thumb(1)), "the drag follows mpv");
    assert_eq!(vp.columns[1].volume.pos, 12, "the held thumb stays put");
    let l = lay(&vp);
    vp.sync(&l, &mix(&[]));
    assert_eq!(vp.ptr.held(), None, "mpv left: its drag ends");
}

#[test]
fn sync_clamps_the_scroll_to_the_programs_left() {
    let apps: Vec<_> = (0..9).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    vp.first = 3;
    let l = lay(&vp);
    vp.sync(&l, &mix(&apps[..7]));
    assert_eq!(vp.first, 1);
    let l = lay(&vp);
    vp.sync(&l, &mix(&apps[..2]));
    assert_eq!(vp.first, 0);
}

#[test]
fn sync_closes_a_device_list_whose_items_changed() {
    let mut vp = VolumePopup::new(&mix(&[]));
    vp.output.open = Some(1);
    vp.input.open = Some(0);
    let l = lay(&vp);
    let mut m = mix(&[]);
    m.outputs.truncate(1);
    m.input = None;
    vp.sync(&l, &m);
    assert_eq!(vp.output.open, None, "the output list lost an item");
    assert_eq!(vp.output.items.len(), 1);
    assert_eq!(vp.input.open, Some(0), "the input list is unchanged");
    m.output = Some(0);
    m.outputs.clear();
    vp.sync(&l, &m);
    assert!(!vp.output.enabled, "no outputs: greyed");
}

#[test]
fn hits_find_the_column_parts_and_the_combos() {
    let vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).track.thumb);
    assert_eq!(hit(&vp, &l, x, y), Hit::Track(1, trackbar::Hit::Thumb));
    let (x, y) = mid(col(&l, 1).mute);
    assert_eq!(hit(&vp, &l, x, y), Hit::Mute(1));
    let (x, y) = mid(col(&l, 1).label);
    assert_eq!(hit(&vp, &l, x, y), Hit::Column(1));
    let (x, y) = mid(l.output.drop);
    assert_eq!(
        hit(&vp, &l, x, y),
        Hit::Combo(Pick::Device(Dir::Output), combo::Hit::Drop)
    );
    assert_eq!(hit(&vp, &l, 10, 10), Hit::Outside);
}

#[test]
fn an_open_list_lies_over_the_columns() {
    let mut m = mix(&[app("mpv", 8)]);
    m.outputs = (0..6).map(|i| format!("Output {i}")).collect();
    let mut vp = VolumePopup::new(&m);
    vp.output.open = Some(0);
    let l = lay(&vp);
    let (x, y) = (l.output.list.x + 4, l.output.list.bottom() - 3);
    assert!(y > col(&l, 0).rect.y, "the list reaches the columns");
    assert_eq!(
        hit(&vp, &l, x, y),
        Hit::Combo(Pick::Device(Dir::Output), combo::Hit::Row(5))
    );
}

#[test]
fn a_greyed_popup_takes_nothing() {
    let mut vp = VolumePopup::new(&master(0, false, false));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 0).track.thumb);
    assert_eq!(vp.press(&l, x, y), Event::None);
    assert!(!vp.dragging());
    let (x, y) = mid(col(&l, 0).mute);
    assert_eq!(vp.press(&l, x, y), Event::None);
    assert_eq!(vp.release(), Event::None);
    assert!(!vp.columns[0].mute);
    assert_eq!(vp.key(&l, form::Key::Up), Event::Redraw);
    assert_eq!(vp.columns[0].volume.pos, 0);
}

#[test]
fn hits_land_on_the_track_the_box_and_outside() {
    let vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let t = &col(&l, 0).track;
    let (x, y) = mid(t.thumb);
    assert_eq!(hit(&vp, &l, x, y), Hit::Track(0, trackbar::Hit::Thumb));
    assert_eq!(
        hit(&vp, &l, x, t.thumb.y - 5),
        Hit::Track(0, trackbar::Hit::Right),
        "above the thumb is louder"
    );
    assert_eq!(
        hit(&vp, &l, x, t.thumb.bottom() + 5),
        Hit::Track(0, trackbar::Hit::Left)
    );
    let (x, y) = mid(col(&l, 0).mute);
    assert_eq!(hit(&vp, &l, x, y), Hit::Mute(0));
    let (x, y) = mid(col(&l, 0).label);
    assert_eq!(hit(&vp, &l, x, y), Hit::Column(0));
    assert_eq!(hit(&vp, &l, 10, 10), Hit::Outside);
}

#[test]
fn a_thumb_drag_follows_the_pointer_up_and_down() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let t = col(&l, 0).track.clone();
    let (x, y) = mid(t.thumb);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert!(vp.dragging());
    assert_eq!(
        vp.motion(&l, x, t.ticks[14]),
        Event::Volume(Channel::Master, 14)
    );
    assert_eq!(
        vp.motion(&l, x + 80, l.panel.y - 50),
        Event::Volume(Channel::Master, STEPS - 1),
        "held off the panel, the thumb still follows"
    );
    vp.sync(&l, &master(3, false, true));
    assert_eq!(
        vp.columns[0].volume.pos,
        STEPS - 1,
        "the held thumb stays put"
    );
    vp.release();
    assert!(!vp.dragging());
    vp.sync(&l, &master(3, false, true));
    assert_eq!(vp.columns[0].volume.pos, 3);
}

#[test]
fn a_thumb_released_after_a_drag_is_hot_under_the_pointer() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    // The host's layout from before the drag: the thumb moves away
    // from where it says.
    let l = lay(&vp);
    let t = col(&l, 0).track.clone();
    let (x, y) = mid(t.thumb);
    vp.press(&l, x, y);
    let to = t.ticks[14];
    assert_eq!(vp.motion(&l, x, to), Event::Volume(Channel::Master, 14));
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Pressed);
    vp.release();
    assert_eq!(
        vp.ptr.of(Part::Thumb(0)),
        Interaction::Hot,
        "the thumb under the pointer is hot"
    );
    // Moved off the thumb where it is now: it goes cold.
    vp.motion(&l, x, y);
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Idle);
}

#[test]
fn a_thumb_moved_by_keys_goes_cold_once_it_leaves_the_pointer() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 0).track.thumb);
    vp.motion(&l, x, y);
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Hot);
    // One position is 6 or 7 px: the 15 px thumb is still under it
    // after one.
    assert_eq!(
        vp.key(&l, form::Key::Up),
        Event::Volume(Channel::Master, 11)
    );
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Hot);
    assert_eq!(
        vp.key(&l, form::Key::Up),
        Event::Volume(Channel::Master, 12)
    );
    assert_eq!(
        vp.ptr.of(Part::Thumb(0)),
        Interaction::Idle,
        "the thumb moved 12 px up, off the pointer"
    );
    assert_eq!(
        vp.key(&l, form::Key::Down),
        Event::Volume(Channel::Master, 11)
    );
    assert_eq!(
        vp.ptr.of(Part::Thumb(0)),
        Interaction::Hot,
        "back under the pointer"
    );
}

#[test]
fn a_thumb_moved_by_the_device_turns_hot_or_cold_under_the_pointer() {
    let theme = theme_for(Interface::Glass);
    let text = TextRenderer::load(&theme.fonts);
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay_with(&vp, &theme, (960, 1052));
    let mut c = Canvas::new(1920, 1080);
    draw(
        &mut c,
        &theme,
        &text,
        &vp,
        &l,
        crate::flyout::Backdrop::None,
    );
    let (x, y) = mid(col(&l, 0).track.thumb);
    assert_eq!(vp.motion(&l, x, y), Event::Redraw);
    assert_eq!(vp.sync(&l, &master(14, false, true)), Event::Redraw);
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Idle);
    assert_eq!(vp.sync(&l, &master(10, false, true)), Event::Redraw);
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Hot);
    assert_eq!(
        vp.sync(&l, &master(10, false, false)),
        Event::Redraw,
        "a greyed thumb lights nothing"
    );
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Idle);
    // Once the pointer left, a moved thumb has nothing to find.
    vp.sync(&l, &master(10, false, true));
    vp.leave();
    assert_eq!(vp.sync(&l, &master(11, false, true)), Event::None);
    assert_eq!(vp.sync(&l, &master(10, false, true)), Event::None);
    assert_eq!(vp.ptr.of(Part::Thumb(0)), Interaction::Idle);
}

#[test]
fn a_press_on_a_stale_layout_takes_the_thumb_where_it_is_now() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    // The layout from before a key moved the thumb up three positions.
    let l = lay(&vp);
    vp.key(&l, form::Key::Up);
    vp.key(&l, form::Key::Up);
    vp.key(&l, form::Key::Up);
    let now = trackbar::at_position(&col(&l, 0).track, 13).thumb;
    let (x, y) = mid(now);
    assert_eq!(vp.press(&l, x, y), Event::Redraw, "held, not stepped");
    assert!(vp.dragging());
    assert_eq!(vp.columns[0].volume.pos, 13);
    vp.release();
    // Where the stale layout's thumb is, the channel below it steps.
    let (x, y) = mid(col(&l, 0).track.thumb);
    assert_eq!(vp.press(&l, x, y), Event::Volume(Channel::Master, 12));
    assert!(!vp.dragging());
}

#[test]
fn a_click_on_the_channel_steps_toward_it() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let t = col(&l, 0).track.clone();
    let x = t.thumb.x + 3;
    assert_eq!(
        vp.press(&l, x, t.thumb.y - 10),
        Event::Volume(Channel::Master, 11)
    );
    vp.release();
    assert_eq!(
        vp.press(&l, x, t.bounds.bottom() - 2),
        Event::Volume(Channel::Master, 10)
    );
}

#[test]
fn a_click_on_mute_flips_it_on_the_release() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 0).mute);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert!(!vp.columns[0].mute, "nothing flips on the press");
    assert_eq!(vp.release(), Event::Mute(Channel::Master, true));
    assert!(vp.columns[0].mute);
    // Dragged off before the release: nothing flips.
    vp.press(&l, x, y);
    vp.motion(&l, 10, 10);
    assert_eq!(vp.release(), Event::None);
    assert!(vp.columns[0].mute);
}

#[test]
fn a_press_outside_closes() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    assert_eq!(vp.press(&l, 10, 10), Event::Close);
}

#[test]
fn keys_move_the_volume_tab_to_mute_and_escape_closes() {
    let mut vp = VolumePopup::new(&master(10, false, true));
    let l = lay(&vp);
    let vol = |p| Event::Volume(Channel::Master, p);
    assert_eq!(vp.key(&l, form::Key::Up), vol(11));
    assert_eq!(vp.key(&l, form::Key::Down), vol(10));
    assert_eq!(vp.key(&l, form::Key::PageUp), vol(14));
    assert_eq!(vp.key(&l, form::Key::End), vol(0));
    assert_eq!(vp.key(&l, form::Key::Home), vol(STEPS - 1));
    assert_eq!(vp.key(&l, form::Key::Space), Event::None);
    assert_eq!(vp.key(&l, form::Key::Tab { back: false }), Event::Redraw);
    assert_eq!(vp.focus, Focus::Mute(0));
    assert_eq!(
        vp.key(&l, form::Key::Space),
        Event::Mute(Channel::Master, true)
    );
    assert_eq!(vp.key(&l, form::Key::Up), Event::None, "Mute has the keys");
    assert_eq!(vp.key(&l, form::Key::Escape), Event::Close);
}

#[test]
fn the_first_key_shows_the_focus_ring() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut vp = VolumePopup::new(&master(STEPS - 1, false, true));
    let l = lay(&vp);
    let t = col(&l, 0).track.clone();
    let ring_px = |vp: &VolumePopup| {
        let mut c = Canvas::new(1920, 1080);
        draw(&mut c, &theme, &text, vp, &l, crate::flyout::Backdrop::None);
        c.get(t.bounds.x, t.bounds.bottom() - 1)
    };
    assert_eq!(ring_px(&vp), theme.colors.button_face.argb());
    assert_eq!(
        vp.key(&l, form::Key::Up),
        Event::Redraw,
        "at the top already, but the ring shows"
    );
    assert_eq!(ring_px(&vp), theme.colors.button_text.argb());
}

#[test]
fn access_names_the_slider_by_its_label() {
    let vp = VolumePopup::new(&master(10, true, true));
    let l = lay(&vp);
    let (mut tree, focus) = accessed(&vp, &l);
    let slider = tree.get_mut(focus).expect("the slider has the focus");
    assert_eq!(slider.role(), Role::Slider);
    assert_eq!(slider.numeric_value(), Some(50.0), "position 10 is 50%");
    assert_eq!(slider.orientation(), Some(accesskit::Orientation::Vertical));
    assert_eq!(slider.labelled_by().len(), 1);
}

#[test]
fn sync_leaves_a_held_thumb_where_the_drag_put_it() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).track.thumb);
    vp.press(&l, x, y);
    vp.sync(&l, &mix(&[app("vlc", 1), app("mpv", 3)]));
    assert_eq!(
        vp.ptr.held(),
        Some(Part::Thumb(2)),
        "the drag moves with mpv"
    );
    assert_eq!(vp.columns[2].volume.pos, 8);
}

#[test]
fn a_program_thumb_drag_writes_its_channel() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let c = col(&l, 1).clone();
    let (x, y) = mid(c.track.thumb);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert_eq!(
        vp.motion(&l, x, c.track.ticks[14]),
        Event::Volume(Channel::App("mpv".into()), 14)
    );
    assert_eq!(vp.focus, Focus::Thumb(1));
}

#[test]
fn a_program_mute_flips_on_release() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).mute);
    vp.press(&l, x, y);
    assert_eq!(vp.release(), Event::Mute(Channel::App("mpv".into()), true));
}

#[test]
fn a_program_column_takes_the_pointer_under_a_greyed_master() {
    let mut m = mix(&[app("mpv", 8)]);
    m.master.live = false;
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let t = col(&l, 1).track.clone();
    assert_eq!(
        vp.press(&l, t.thumb.x + 3, t.thumb.y - 10),
        Event::Volume(Channel::App("mpv".into()), 9)
    );
    assert_eq!(vp.focus, Focus::Thumb(1));
}

#[test]
fn the_wheel_over_a_column_steps_that_column() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).label);
    assert_eq!(
        vp.scroll(&l, x, y, -WHEEL_ROWS),
        Event::Volume(Channel::App("mpv".into()), 9),
        "one notch up is one position louder"
    );
    assert_eq!(
        vp.scroll(&l, x, y, -2 * WHEEL_ROWS),
        Event::Volume(Channel::App("mpv".into()), 11)
    );
    assert_eq!(vp.columns[0].volume.pos, 10, "master unchanged");
    assert_eq!(vp.focus, Focus::Thumb(0), "the focus stays");
}

#[test]
fn the_wheel_elsewhere_steps_master() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(l.separator);
    assert_eq!(
        vp.scroll(&l, x, y, WHEEL_ROWS),
        Event::Volume(Channel::Master, 9)
    );
    assert_eq!(
        vp.scroll(&l, 5, 5, -3 * WHEEL_ROWS),
        Event::Volume(Channel::Master, 12),
        "outside the panel too"
    );
}

#[test]
fn the_wheel_over_masters_column_steps_master() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 0).track.bounds);
    assert_eq!(
        vp.scroll(&l, x, y, -WHEEL_ROWS),
        Event::Volume(Channel::Master, 11)
    );
}

#[test]
fn the_wheel_over_a_closed_device_combo_steps_master_and_keeps_the_device() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (x, y) = mid(l.output.field);
    assert_eq!(
        vp.scroll(&l, x, y, -WHEEL_ROWS),
        Event::Volume(Channel::Master, 11)
    );
    assert_eq!(vp.output.selected, 0, "the default output stays");
    let (x, y) = mid(l.input.field);
    assert_eq!(
        vp.scroll(&l, x, y, WHEEL_ROWS),
        Event::Volume(Channel::Master, 10)
    );
    assert_eq!(vp.input.selected, 0, "the default input stays");
}

#[test]
fn the_rows_of_a_notch_one_by_one_step_one_position() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let mut turn = |rows| vp.scroll(&l, 5, 5, rows);
    assert_eq!(turn(1), Event::None);
    assert_eq!(turn(1), Event::None);
    assert_eq!(turn(1), Event::Volume(Channel::Master, 9));
    assert_eq!(turn(-2), Event::None);
    assert_eq!(turn(-1), Event::Volume(Channel::Master, 10));
}

#[test]
fn the_rows_of_a_notch_stay_with_their_column() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8), app("firefox", 8)]));
    let l = lay(&vp);
    let (one, two) = (mid(col(&l, 1).track.bounds), mid(col(&l, 2).track.bounds));
    assert_eq!(vp.scroll(&l, one.0, one.1, 2), Event::None);
    let mut turn = |rows| vp.scroll(&l, two.0, two.1, rows);
    assert_eq!(turn(1), Event::None, "another column");
    assert_eq!(turn(1), Event::None);
    assert!(matches!(turn(1), Event::Volume(Channel::App(_), 7)));
}

#[test]
fn a_wheel_burst_clamps_at_either_end() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    assert_eq!(
        vp.scroll(&l, 5, 5, -11 * WHEEL_ROWS),
        Event::Volume(Channel::Master, STEPS - 1),
        "11 notches from 10 clamp at 20"
    );
    assert_eq!(vp.scroll(&l, 5, 5, -WHEEL_ROWS), Event::None);
    assert_eq!(
        vp.scroll(&l, 5, 5, 99 * WHEEL_ROWS),
        Event::Volume(Channel::Master, 0)
    );
}

#[test]
fn the_wheel_does_nothing_to_a_greyed_master() {
    let mut m = mix(&[]);
    m.master.live = false;
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    assert_eq!(vp.scroll(&l, 5, 5, -WHEEL_ROWS), Event::None);
}

#[test]
fn tab_walks_the_combos_then_each_column() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    vp.focus = Focus::Output;
    let order: Vec<Focus> = (0..7)
        .map(|_| {
            vp.key(&l, form::Key::Tab { back: false });
            vp.focus
        })
        .collect();
    assert_eq!(
        order,
        [
            Focus::Input,
            Focus::Thumb(0),
            Focus::Mute(0),
            Focus::Thumb(1),
            Focus::Mute(1),
            Focus::Device(1),
            Focus::Settings
        ]
    );
    vp.key(&l, form::Key::Tab { back: true });
    assert_eq!(vp.focus, Focus::Device(1), "Shift+Tab walks back");
}

#[test]
fn tab_passes_over_what_is_greyed() {
    let mut m = mix(&[app("mpv", 8)]);
    m.master.live = false;
    m.inputs.clear();
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    vp.focus = Focus::Output;
    vp.key(&l, form::Key::Tab { back: false });
    assert_eq!(vp.focus, Focus::Thumb(1));
}

#[test]
fn keys_act_on_the_focused_program() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let mpv = || Channel::App("mpv".into());
    vp.focus = Focus::Thumb(1);
    assert_eq!(vp.key(&l, form::Key::Up), Event::Volume(mpv(), 9));
    assert_eq!(vp.key(&l, form::Key::PageDown), Event::Volume(mpv(), 5));
    vp.key(&l, form::Key::Tab { back: false });
    assert_eq!(vp.key(&l, form::Key::Space), Event::Mute(mpv(), true));
    assert_eq!(vp.columns[0].volume.pos, 10, "master unchanged");
    vp.focus = Focus::Output;
    assert_eq!(vp.key(&l, form::Key::Up), Event::None);
}

#[test]
fn focusing_a_hidden_program_scrolls_it_into_view() {
    let apps: Vec<_> = (0..8).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&one_output(&apps));
    let l = lay(&vp);
    vp.focus = Focus::Mute(6);
    vp.key(&l, form::Key::Tab { back: false });
    assert_eq!(vp.focus, Focus::Thumb(7));
    assert_eq!(vp.first, 1);
    vp.focus = Focus::Thumb(0);
    vp.key(&l, form::Key::Tab { back: false });
    vp.key(&l, form::Key::Tab { back: false });
    assert_eq!(vp.focus, Focus::Thumb(1));
    assert_eq!(vp.first, 0, "back to the first program");
    vp.first = 2;
    assert_eq!(
        vp.key(&l, form::Key::Up),
        Event::Volume(Channel::App("p0".into()), 11)
    );
    assert_eq!(vp.first, 0, "a key on a hidden program shows it");
}

#[test]
fn the_bar_arrows_scroll_the_programs() {
    let apps: Vec<_> = (0..8).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    let l = lay(&vp);
    let bar = l.bar.unwrap();
    assert_eq!(vp.press(&l, bar.right() - 4, bar.y + 4), Event::Redraw);
    vp.release();
    assert_eq!(vp.first, 1);
    let l = lay(&vp);
    assert!(l.columns[1].is_none() && l.columns[7].is_some() && l.columns[8].is_none());
    vp.press(&l, bar.right() - 4, bar.y + 4);
    vp.release();
    vp.press(&l, bar.right() - 4, bar.y + 4);
    assert_eq!(vp.first, 2, "clamped at the last page");
    vp.release();
    vp.press(&l, bar.x + 4, bar.y + 4);
    assert_eq!(vp.first, 1, "the left arrow scrolls back");
}

#[test]
fn the_wheel_over_the_bar_scrolls_the_programs() {
    let apps: Vec<_> = (0..8).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    let l = lay(&vp);
    let (x, y) = mid(l.bar.unwrap());
    assert_eq!(vp.scroll(&l, x, y, WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.first, 1, "one notch down is one column on");
    assert_eq!(vp.columns[0].volume.pos, 10, "master unchanged");
    assert_eq!(vp.scroll(&l, x, y, 3 * WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.first, 2, "clamped at the last page");
    assert_eq!(vp.scroll(&l, x, y, WHEEL_ROWS), Event::None);
    assert_eq!(vp.scroll(&l, x, y, -WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.first, 1);
    assert_eq!(vp.scroll(&l, x, y, -5 * WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.first, 0);
    assert_eq!(vp.scroll(&l, x, y, -WHEEL_ROWS), Event::None);
}

#[test]
fn the_bar_track_pages_and_the_thumb_drags() {
    let apps: Vec<_> = (0..14).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    let l = lay(&vp);
    let bar = l.bar.unwrap();
    vp.press(&l, bar.right() - 20, bar.y + 4);
    vp.release();
    assert_eq!(vp.first, 6, "a page is six columns");
    vp.press(&l, bar.right() - 20, bar.y + 4);
    vp.release();
    assert_eq!(vp.first, 8, "clamped at the last page");
    let l = lay(&vp);
    let thumb = bar_parts(&vp, &l, bar).thumb.unwrap();
    let (x, y) = mid(thumb);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert_eq!(vp.ptr.held(), Some(Part::Bar(ScrollHit::Thumb)));
    assert_eq!(vp.motion(&l, x - 1000, y + 60), Event::Redraw);
    assert_eq!(vp.first, 0, "held off the bar, the thumb still follows");
    assert_eq!(vp.motion(&l, x - 1000, y), Event::None, "nothing moved");
    vp.release();
    assert_eq!(vp.ptr.held(), None);
}

#[test]
fn picking_a_listed_output_sets_the_default() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert!(vp.output.open.is_some());
    vp.release();
    let l = lay(&vp);
    let row = l.output.list.y + 1 + l.output.row_h + 2;
    assert_eq!(
        vp.press(&l, l.output.list.x + 10, row),
        Event::Default(Dir::Output, 1)
    );
    assert!(vp.output.open.is_none());
}

#[test]
fn a_press_off_an_open_list_only_closes_it() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let (x, y) = mid(l.input.drop);
    vp.press(&l, x, y);
    vp.release();
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 1).mute);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert!(!matches!(vp.release(), Event::Mute(..)));
    assert!(vp.input.open.is_none());
    assert!(!vp.columns[1].mute, "the Mute under it was not flipped");
    assert_eq!(
        vp.press(&l, 5, 5),
        Event::Close,
        "a second press outside closes"
    );
}

#[test]
fn opening_one_list_closes_the_other() {
    // The Input list drops clear of the Output row; the Output list
    // would lie over the Input row.
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (x, y) = mid(l.input.drop);
    vp.press(&l, x, y);
    vp.release();
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    vp.release();
    assert!(vp.input.open.is_none(), "the first press closes Input");
    assert!(vp.output.open.is_none(), "and does nothing else");
    let l = lay(&vp);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert!(vp.output.open.is_some());
    assert_eq!(vp.focus, Focus::Output);
}

#[test]
fn the_list_arrows_and_track_scroll_it_and_its_thumb_stays() {
    let mut m = mix(&[]);
    m.outputs = (0..12).map(|i| format!("Sink {i}")).collect();
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    vp.press(&l, x, y);
    vp.release();
    let l = lay(&vp);
    let sb = l.output.scrollbar.expect("12 devices outgrow 8 rows");
    let parts = |top| scrollbar_parts(sb, 1, top, 8, 12, false, l.output.thumb_min);
    let (x, y) = mid(parts(0).forward);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    vp.release();
    assert_eq!(vp.output.top, 1, "the down arrow scrolls a row");
    let under = parts(1).thumb.unwrap().bottom() + 2;
    assert_eq!(vp.press(&l, x, under), Event::Redraw);
    vp.release();
    assert_eq!(vp.output.top, 4, "the track pages, clamped at the end");
    assert_eq!(vp.press(&l, x, y), Event::None, "already at the end");
    vp.release();
    let (x, y) = mid(parts(4).thumb.unwrap());
    assert_eq!(vp.press(&l, x, y), Event::None);
    assert_eq!(vp.motion(&l, x, y - 40), Event::None, "no drag");
    vp.release();
    assert_eq!(vp.output.top, 4);
    assert!(vp.output.open.is_some(), "the list stays open");
}

#[test]
fn down_on_a_closed_output_picks_the_next_device() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    vp.focus = Focus::Output;
    assert_eq!(vp.key(&l, form::Key::Down), Event::Default(Dir::Output, 1));
    assert_eq!(vp.key(&l, form::Key::Down), Event::None, "already last");
    assert_eq!(vp.key(&l, form::Key::Home), Event::Default(Dir::Output, 0));
}

#[test]
fn keys_on_an_open_list_move_the_highlight_and_enter_takes_it() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    vp.focus = Focus::Output;
    assert_eq!(vp.key(&l, form::Key::Drop), Event::Redraw);
    assert_eq!(vp.output.open, Some(0));
    assert_eq!(vp.key(&l, form::Key::Down), Event::Redraw);
    assert_eq!(vp.output.open, Some(1));
    assert_eq!(vp.output.selected, 0, "the highlight moves, not the pick");
    assert_eq!(vp.key(&l, form::Key::Enter), Event::Default(Dir::Output, 1));
    assert!(vp.output.open.is_none());
    vp.key(&l, form::Key::Drop);
    assert_eq!(vp.key(&l, form::Key::Enter), Event::Redraw, "no change");
    assert!(vp.output.open.is_none());
}

#[test]
fn escape_closes_an_open_list_before_the_popup() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    vp.press(&l, x, y);
    vp.release();
    assert_eq!(vp.key(&l, form::Key::Escape), Event::Redraw);
    assert_eq!(vp.key(&l, form::Key::Escape), Event::Close);
}

#[test]
fn the_wheel_over_an_open_list_scrolls_it() {
    let mut m = mix(&[]);
    m.outputs = (0..12).map(|i| format!("Sink {i}")).collect();
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    vp.press(&l, x, y);
    vp.release();
    let l = lay(&vp);
    assert!(l.output.scrollbar.is_some(), "12 devices outgrow 8 rows");
    let (x, y) = mid(l.output.list);
    assert_eq!(vp.scroll(&l, x, y, 2), Event::Redraw);
    assert_eq!(vp.output.top, 2);
    assert_eq!(vp.columns[0].volume.pos, 10, "master unchanged");
}

#[test]
fn a_device_list_change_closes_the_open_list() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    vp.press(&l, x, y);
    vp.release();
    let mut m = mix(&[]);
    m.outputs = vec!["Speakers".into()];
    m.output = Some(0);
    vp.sync(&l, &m);
    assert!(vp.output.open.is_none());
    assert_eq!(vp.output.selected, 0);
    assert_eq!(vp.output.items.len(), 1);
}

#[test]
fn no_devices_greys_the_row() {
    let mut m = mix(&[]);
    m.inputs.clear();
    m.input = None;
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    assert!(!vp.input.enabled);
    let (x, y) = mid(l.input.drop);
    assert_eq!(vp.press(&l, x, y), Event::None);
    assert!(vp.input.open.is_none());
    vp.focus = Focus::Input;
    assert_eq!(vp.key(&l, form::Key::Drop), Event::Redraw, "the first key");
    assert_eq!(vp.key(&l, form::Key::Drop), Event::None);
    assert!(vp.input.open.is_none());
}

#[test]
fn sync_ends_a_press_on_a_rebuilt_combo_or_a_bar_that_went() {
    let apps: Vec<_> = (0..7).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    let l = lay(&vp);
    vp.ptr.press(Some(Part::Bar(ScrollHit::Forward)), false);
    vp.sync(&l, &mix(&apps[..7]));
    assert_eq!(
        vp.ptr.held(),
        Some(Part::Bar(ScrollHit::Forward)),
        "seven programs keep the bar and its press"
    );
    vp.sync(&l, &mix(&apps[..6]));
    assert_eq!(vp.ptr.lit(), None, "six programs: the bar went");
    vp.ptr
        .press(Some(Part::Combo(Pick::Device(Dir::Output))), false);
    vp.sync(&l, &mix(&apps[..5]));
    assert_eq!(
        vp.ptr.held(),
        Some(Part::Combo(Pick::Device(Dir::Output))),
        "the same devices keep the press"
    );
    let mut m = mix(&apps[..5]);
    m.outputs.pop();
    vp.sync(&l, &m);
    assert_eq!(vp.ptr.lit(), None, "the outputs changed: the press ends");
}

fn drawn(theme: &Theme, vp: &VolumePopup) -> (Canvas, Layout) {
    let text = TextRenderer::load(&theme.fonts);
    let l = lay_with(vp, theme, (960, 1052));
    let mut c = Canvas::new(1920, 1080);
    draw(&mut c, theme, &text, vp, &l, crate::flyout::Backdrop::None);
    (c, l)
}

fn inked(c: &Canvas, r: Rect, ink: u32) -> usize {
    (r.x..r.right())
        .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) == ink)
        .count()
}

/// With a second dialog font of 9 px a glyph loaded, "Output:" sizes the label column at 63 px and master's "Volume" inks six pens from 21 px in.
#[test]
fn the_text_is_set_in_the_second_dialog_font() {
    let theme = Theme::default();
    let px = theme.fonts.size_px;
    let text = TextRenderer::load(&theme.fonts).with_shell_dlg(TextRenderer::stub(px, |_| 9));
    let vp = VolumePopup::new(&mix(&[]));
    let l = layout(
        &vp,
        &theme,
        &text,
        (960, 1052),
        Edge::Bottom,
        Rect::new(0, 0, 1920, 1080),
    );
    assert_eq!(l.output_label.width, 63, "Output: in the second font");
    let mut c = Canvas::new(1920, 1080);
    draw(
        &mut c,
        &theme,
        &text,
        &vp,
        &l,
        crate::flyout::Backdrop::None,
    );
    let name = col(&l, 0).label;
    let ink = theme.colors.button_text.argb();
    let pens: Vec<i32> = (name.x..name.right())
        .filter(|&x| (name.y..name.bottom()).any(|y| c.get(x, y) == ink))
        .map(|x| x - name.x)
        .collect();
    assert_eq!(pens, [21, 30, 39, 48, 57, 66], "Volume's six pens");
}

#[test]
fn a_program_icon_draws_centred_over_its_name() {
    let theme = Theme::default();
    let mut a = app("mpv", 8);
    let mut icon = Canvas::new(32, 32);
    icon.fill_rect(Rect::new(0, 0, 32, 32), theme.colors.hilight);
    a.icon = Some(icon);
    let vp = VolumePopup::new(&mix(&[a]));
    let (c, l) = drawn(&theme, &vp);
    let r = col(&l, 1).icon.expect("the program has an icon");
    assert_eq!(c.get(r.x, r.y), theme.colors.hilight.argb());
    assert_eq!(
        c.get(r.right() - 1, r.bottom() - 1),
        theme.colors.hilight.argb()
    );
    assert_eq!(c.get(r.x - 1, r.y), theme.colors.button_face.argb());
}

#[test]
fn a_long_program_name_is_cut_to_its_column() {
    let theme = Theme::default();
    let ink = theme.colors.button_text.argb();
    let mut a = app("ff", 8);
    a.label = "Firefox Developer Edition playing a very long title".into();
    let vp = VolumePopup::new(&mix(&[a, app("mpv", 8)]));
    let (c, l) = drawn(&theme, &vp);
    let next = col(&l, 2).rect;
    let label = col(&l, 1).label;
    let spill = (label.y..label.bottom())
        .filter(|&y| c.get(next.x + 1, y) == ink)
        .count();
    assert_eq!(spill, 0, "no text spills into the next column");
    let gutter = NAME_PAD;
    let left = Rect::new(label.x, label.y, gutter, label.height);
    assert_eq!(inked(&c, left, ink), 0, "clear on the left");
    let right = Rect::new(label.right() - gutter, label.y, gutter, label.height);
    assert_eq!(inked(&c, right, ink), 0, "clear on the right");
    assert!(inked(&c, label, ink) > 0, "the cut name is drawn");
}

#[test]
fn only_a_programs_cut_name_reads_out_for_its_tip() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut long = app("ff", 8);
    long.label = "Firefox: A song title far too long for its column".into();
    let mut vp = VolumePopup::new(&mix(&[long, app("mpv", 8)]));
    let l = lay(&vp);
    let name = |vp: &VolumePopup, (x, y)| cut_name(vp, &theme, &text, &l, x, y);
    assert_eq!(
        name(&vp, mid(col(&l, 1).label)),
        Some((
            1,
            "Firefox: A song title far too long for its column".into()
        ))
    );
    assert_eq!(name(&vp, mid(col(&l, 2).label)), None, "mpv is drawn whole");
    assert_eq!(name(&vp, mid(col(&l, 0).label)), None, "master has no tip");
    assert_eq!(
        name(&vp, mid(col(&l, 1).level)),
        None,
        "nor has the level row"
    );
    vp.output.open = Some(0);
    assert_eq!(
        name(&vp, mid(col(&l, 1).label)),
        None,
        "an open list covers the names"
    );
}

/// Two programs whose names share a start past the column's width.
fn twins() -> VolumePopup {
    let mut dummy = app("sd-dummy", 8);
    dummy.label = "speech-dispatcher-dummy".into();
    let mut espeak = app("sd-espeak", 8);
    espeak.label = "speech-dispatcher-espeak-ng".into();
    VolumePopup::new(&mix(&[dummy, espeak]))
}

#[test]
fn names_that_would_cut_the_same_are_cut_in_the_middle() {
    let vp = twins();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let (c, l) = drawn(&theme_for(look), &vp);
        assert_ne!(
            name_pixels(&c, &l, 1),
            name_pixels(&c, &l, 2),
            "{look:?}: the two names read apart"
        );
    }
}

/// A name row as drawn, its pixels from the row's left edge.
fn name_pixels(c: &Canvas, l: &Layout, i: usize) -> Vec<u32> {
    let r = col(l, i).label;
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| c.get(x, y)))
        .collect()
}

#[test]
fn a_name_keeps_its_cut_as_its_twin_scrolls_out_of_view() {
    let mut apps: Vec<_> = (0..5).map(|i| app(&format!("p{i}"), 10)).collect();
    for (key, name) in [
        ("sd-dummy", "speech-dispatcher-dummy"),
        ("sd-espeak", "speech-dispatcher-espeak-ng"),
    ] {
        let mut a = app(key, 8);
        a.label = name.into();
        apps.push(a);
    }
    let mut vp = VolumePopup::new(&mix(&apps));
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = theme_for(look);
        vp.first = 1;
        let (c, l) = drawn(&theme, &vp);
        assert!(l.columns[7].is_some(), "{look:?}: espeak-ng in view");
        let both = name_pixels(&c, &l, 6);
        vp.first = 0;
        let (c, l) = drawn(&theme, &vp);
        assert!(l.columns[7].is_none(), "{look:?}: espeak-ng scrolled out");
        assert_eq!(
            name_pixels(&c, &l, 6),
            both,
            "{look:?}: dummy is cut as it is beside espeak-ng"
        );
    }
}

/// `vp` drawn in each look at scale 1 and 2, with program 2's whole name in its tip, pinned as
/// `pin`.
fn pin_cut_name_and_tip(vp: &VolumePopup, pin: &str) {
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = theme_for(look);
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = Theme {
                look: base.look.at_scale(s),
                ..base.clone()
            };
            let bounds = Rect::new(0, 0, 480, 380);
            let l = layout(vp, &theme, &text, (240, 376), Edge::Bottom, bounds);
            let mut c = Canvas::with_scale(480, 380, s);
            draw(&mut c, &theme, &text, vp, &l, crate::flyout::Backdrop::None);
            let at = mid(col(&l, 2).label);
            let (_, full) = cut_name(vp, &theme, &text, &l, at.0, at.1).expect("the name is cut");
            c.report_tip(crate::raster::ReportedTip { text: full, at });
            form::draw_tip(&mut c, &text, &theme).expect("the tip is drawn");
            got.push((format!("{look:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check(pin, &got);
}

/// [`twins`], with the second's whole name in its tip.
#[test]
fn names_cut_apart_and_their_tip_are_pinned_in_each_look_at_scale_1_and_2() {
    pin_cut_name_and_tip(&twins(), "controls/volume_popup_twin_names");
}

/// A program named with what it plays, cut in its column, with the tip of its whole name.
#[test]
fn a_cut_stream_name_and_its_tip_are_pinned_in_each_look_at_scale_1_and_2() {
    let mut tone = app("pw-play", 8);
    tone.label = "pw-play: I23tone".into();
    let mut song = app("firefox", 16);
    song.label = "Firefox: Evening Mix by The Band (Live)".into();
    let vp = VolumePopup::new(&mix(&[tone, song]));
    pin_cut_name_and_tip(&vp, "controls/volume_popup_stream_tip");
}

#[test]
fn seven_programs_scrolled_by_one_draw_the_scrollbar_under_them() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let apps: Vec<_> = (0..7).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    vp.first = 1;
    let (c, l) = drawn(&theme, &vp);
    let bar = l.bar.expect("seven programs scroll");
    // The left arrow button's raised face.
    assert_eq!(c.get(bar.x + 1, bar.y + 1), cs.button_hilight.argb());
    let thumb = bar_parts(&vp, &l, bar).thumb.expect("the bar has a thumb");
    assert!(
        thumb.x > bar.x + 16,
        "scrolled by one, the thumb moved right"
    );
    assert_eq!(
        c.get(thumb.right() - 1, thumb.bottom() - 1),
        cs.button_dk_shadow.argb(),
        "the thumb's raised edge"
    );
    assert_ne!(
        c.get(bar.x + 16, bar.bottom() - 1),
        cs.button_dk_shadow.argb(),
        "no thumb at the track's left end"
    );
    assert!(l.columns[1].is_none(), "p0 scrolled out of view");
    let t = &col(&l, 6).track;
    assert_eq!(
        c.get(t.channel.x, t.channel.y + 14),
        cs.button_shadow.argb(),
        "p5 draws in the last slot"
    );
}

#[test]
fn a_focused_program_thumb_draws_the_ring_once_keys_are_used() {
    let theme = Theme::default();
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 20), app("mpv", 20)]));
    vp.focus = Focus::Thumb(2);
    let t = col(&lay(&vp), 2).track.clone();
    let corner = |vp: &VolumePopup| {
        let (c, _) = drawn(&theme, vp);
        c.get(t.bounds.x, t.bounds.bottom() - 1)
    };
    assert_eq!(corner(&vp), theme.colors.button_face.argb());
    vp.cues = true;
    assert_eq!(corner(&vp), theme.colors.button_text.argb());
}

#[test]
fn an_open_list_draws_over_the_columns() {
    let theme = Theme::default();
    let mut m = mix(&[app("mpv", 8)]);
    m.outputs = (0..6).map(|i| format!("Output {i}")).collect();
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    vp.press(&l, x, y);
    vp.release();
    assert!(vp.output.open.is_some(), "the press opened the list");
    let (c, l) = drawn(&theme, &vp);
    let list = l.output.list;
    assert!(
        list.bottom() > l.separator.y,
        "the list covers the separator"
    );
    assert_eq!(
        c.get(list.x, list.y + 5),
        theme.colors.button_text.argb(),
        "the list's 1 px frame"
    );
    assert_eq!(
        c.get(list.right() - 4, l.separator.y),
        theme.colors.window.argb(),
        "the list hides the separator"
    );
}

#[test]
fn greyed_master_and_empty_input_draw_greyed() {
    let theme = Theme::default();
    let mut m = mix(&[]);
    m.master.live = false;
    m.inputs.clear();
    m.input = None;
    let vp = VolumePopup::new(&m);
    let (c, l) = drawn(&theme, &vp);
    let f = l.input.field;
    assert_eq!(
        c.get(f.x + 4, f.y + 4),
        theme.colors.button_face.argb(),
        "a greyed field is face coloured"
    );
    let ink = theme.colors.button_text.argb();
    assert_eq!(inked(&c, l.input_label, ink), 0, "Input: greys");
    assert!(inked(&c, l.output_label, ink) > 0, "Output: stays black");
    assert_eq!(
        inked(&c, col(&l, 0).label, ink),
        0,
        "a greyed Volume has no black ink"
    );
}

#[test]
fn no_devices_draws_both_rows_greyed_saying_so() {
    let theme = Theme::default();
    let face = theme.colors.button_face.argb();
    let mut m = mix(&[]);
    m.outputs.clear();
    m.output = None;
    m.inputs.clear();
    m.input = None;
    let vp = VolumePopup::new(&m);
    let (c, l) = drawn(&theme, &vp);
    let ink = theme.colors.button_text.argb();
    for (name, label, f) in [
        ("Output", l.output_label, &l.output),
        ("Input", l.input_label, &l.input),
    ] {
        assert_eq!(inked(&c, label, ink), 0, "{name}: its label greys");
        assert_eq!(inked(&c, f.text, ink), 0, "{name}: no black text");
        assert!(
            inked(&c, f.text, face) < (f.text.width * f.text.height) as usize,
            "{name}: the field writes something, greyed"
        );
    }
    assert_eq!(vp.output.items[0].text, no_device());
    assert_eq!(vp.input.items[0].text, no_device());
    let (tree, _) = accessed(&vp, &l);
    for name in ["Output", "Input"] {
        let id = tree.find(Role::ComboBox, name).expect("the combo");
        assert!(
            tree.get(id).is_some_and(|n| n.is_disabled()),
            "{name}: disabled"
        );
    }
    assert!(
        tree.find(Role::ListBoxOption, &no_device()).is_some(),
        "a reader hears there is no device"
    );
}

#[test]
fn blue_and_glass_draw_the_same_parts_in_their_own_art() {
    let classic = Theme::default();
    let vp = VolumePopup::new(&mix(&[app("firefox", 16), app("mpv", 8)]));
    let (cc, cl) = drawn(&classic, &vp);
    for look in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(look);
        let (c, l) = drawn(&theme, &vp);
        // Glass frames the panel as a window round white, 12 px wider
        // and taller about the same anchor: its columns stand 6 px
        // higher, where Blue's stand as Classic's.
        let (fill, up) = if look == Interface::Glass {
            (theme.colors.window, 6)
        } else {
            (theme.colors.button_face, 0)
        };
        assert_eq!(
            c.get(l.panel.x + 10, l.panel.y + 10),
            fill.argb(),
            "{look:?}: the panel is filled"
        );
        assert_eq!(
            l.columns[1].as_ref().map(|c| c.rect),
            cl.columns[1].as_ref().map(|c| Rect::new(
                c.rect.x,
                c.rect.y - up,
                c.rect.width,
                c.rect.height
            )),
            "{look:?}: the same geometry as Classic"
        );
        let face = theme.colors.button_face.argb();
        let thumb = |c: &Canvas, i: usize| {
            let t = col(&l, i).track.thumb;
            (t.x..t.right())
                .flat_map(|x| (t.y..t.bottom()).map(move |y| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .collect::<Vec<_>>()
        };
        for i in 0..3 {
            let own = thumb(&c, i);
            assert!(
                own.iter().any(|&p| p != face),
                "{look:?}: column {i}'s thumb draws"
            );
            assert_ne!(
                own,
                thumb(&cc, i),
                "{look:?}: column {i}'s thumb wears its own art"
            );
        }
        let f = l.output.field;
        let row = |c: &Canvas| {
            (f.x..f.right())
                .map(|x| c.get(x, f.y + 1))
                .collect::<Vec<_>>()
        };
        assert!(
            row(&c).iter().any(|&p| p != face),
            "{look:?}: the combo draws"
        );
        assert_ne!(row(&c), row(&cc), "{look:?}: the combo wears its own art");
    }
}

fn accessed(vp: &VolumePopup, l: &Layout) -> (Tree, NodeId) {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut tree = Tree::window("", (1920, 1080));
    let focus = vp.access(l, &text, theme.fonts.size_px, &mut tree, access::ROOT);
    (tree, focus)
}

#[test]
fn an_open_device_list_has_its_rows_and_the_focus_on_the_highlighted_one() {
    let mut vp = VolumePopup::new(&mix(&[]));
    let l = lay(&vp);
    let (tree, _) = accessed(&vp, &l);
    let output = tree
        .find(Role::ComboBox, "Output")
        .expect("the Output combo");
    let rows = |tree: &Tree| {
        tree.nodes()
            .filter(|(_, n)| n.role() == Role::ListBoxOption)
            .map(|(_, n)| (n.label().unwrap_or("").to_string(), n.is_selected()))
            .collect::<Vec<_>>()
    };
    let got = rows(&tree);
    assert!(
        got.contains(&("Speakers".into(), Some(true))),
        "the picked output is selected: {got:?}"
    );
    assert!(got.contains(&("Headphones".into(), Some(false))));
    assert!(got.contains(&("Microphone".into(), Some(true))));
    assert_eq!(tree.get(output).and_then(|n| n.is_expanded()), Some(false));
    vp.focus = Focus::Output;
    vp.key(&l, form::Key::Drop);
    vp.key(&l, form::Key::Down);
    let (tree, focus) = accessed(&vp, &l);
    let row = tree.get(focus).expect("the focused node");
    assert_eq!(row.role(), Role::ListBoxOption);
    assert_eq!(
        row.label(),
        Some("Headphones"),
        "the highlighted row has the focus"
    );
    let output = tree
        .find(Role::ComboBox, "Output")
        .expect("the Output combo");
    assert_eq!(tree.get(output).and_then(|n| n.is_expanded()), Some(true));
}

#[test]
fn access_lists_the_choosers_and_each_column() {
    let mut a = app("tj", 8);
    a.label = "Tom & Jerry".into();
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8), a]));
    let l = lay(&vp);
    let (tree, focus) = accessed(&vp, &l);
    let role = |tree: &Tree, id| tree.get(id).map(|n| n.role());
    assert_eq!(role(&tree, focus), Some(Role::Slider));
    assert!(tree.find(Role::ComboBox, "Output").is_some());
    assert!(tree.find(Role::ComboBox, "Input").is_some());
    for name in [&volume(), "mpv", "Tom & Jerry"] {
        let g = tree.find(Role::Group, name).expect("a group per column");
        let kids = tree
            .get(g)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        let roles: Vec<_> = kids.iter().map(|&k| role(&tree, k)).collect();
        assert!(roles.contains(&Some(Role::Slider)), "{name}: a slider");
        assert!(roles.contains(&Some(Role::Button)), "{name}: Mute");
    }
    vp.focus = Focus::Input;
    let (tree, focus) = accessed(&vp, &l);
    assert_eq!(Some(focus), tree.find(Role::ComboBox, "Input"));
    vp.focus = Focus::Mute(2);
    let (tree, focus) = accessed(&vp, &l);
    assert_eq!(role(&tree, focus), Some(Role::Button));
    assert_eq!(
        tree.get(focus).map(|n| n.bounds()),
        Some(Some(access::bounds(col(&l, 2).mute))),
        "the focus is on the second program's Mute"
    );
}

/// Writes target/volumepopup-preview.png: Classic, Blue and Glass states.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_volumepopup() {
    let (w, h) = (480, 420);
    let mut c = Canvas::new(4 * w as u32, 2 * h as u32);
    let classic = Theme::default();
    let blue = theme_for(Interface::Blue);
    let glass = theme_for(Interface::Glass);
    let two = || {
        let mut a = app("firefox", 16);
        a.label = "Firefox".into();
        let mut b = app("mpv", 8);
        b.mute = true;
        mix(&[a, b])
    };
    let mut focused = VolumePopup::new(&two());
    focused.focus = Focus::Thumb(2);
    focused.cues = true;
    let mut open = VolumePopup::new(&two());
    open.output.toggle();
    let mut greyed = two();
    greyed.master.live = false;
    greyed.outputs.clear();
    greyed.inputs.clear();
    let apps: Vec<_> = (0..7)
        .map(|i| app(&format!("Program {i}"), 3 * i))
        .collect();
    let mut seven = VolumePopup::new(&mix(&apps));
    seven.first = 1;
    let cases: [(&Theme, VolumePopup, Rect); 6] = [
        (&classic, focused, Rect::new(0, 0, w, h)),
        (&classic, open, Rect::new(w, 0, w, h)),
        (
            &classic,
            VolumePopup::new(&greyed),
            Rect::new(2 * w, 0, w, h),
        ),
        (&classic, seven, Rect::new(0, h, 2 * w, h)),
        (&blue, VolumePopup::new(&two()), Rect::new(2 * w, h, w, h)),
        (&glass, VolumePopup::new(&two()), Rect::new(3 * w, h, w, h)),
    ];
    for (theme, vp, r) in &cases {
        let text = TextRenderer::load(&theme.fonts);
        let anchor = (r.x + r.width / 2, r.bottom() - 4);
        let l = layout(vp, theme, &text, anchor, Edge::Bottom, *r);
        draw(&mut c, theme, &text, vp, &l, crate::flyout::Backdrop::None);
    }
    crate::raster::write_preview(&c, "volumepopup-preview.png");
}

fn track(playing: bool) -> NowPlaying {
    NowPlaying {
        title: "Evening Mix".into(),
        artist: "The Band".into(),
        playing,
        can_previous: true,
        can_next: true,
        can_play: true,
        can_pause: true,
    }
}

fn with_track(apps: &[AppLevel], np: NowPlaying) -> Mix {
    Mix {
        playing: Some(np),
        ..mix(apps)
    }
}

#[test]
fn the_middle_button_pauses_a_playing_track_and_plays_a_paused_one() {
    let mut np = track(true);
    np.can_play = false;
    assert_eq!(
        np.glyph(Transport::PlayPause),
        (MediaGlyph::Pause, "Pause".to_string())
    );
    assert!(np.can(Transport::PlayPause), "Pause follows CanPause");
    np.playing = false;
    assert_eq!(
        np.glyph(Transport::PlayPause),
        (MediaGlyph::Play, "Play".to_string())
    );
    assert!(!np.can(Transport::PlayPause), "Play follows CanPlay");
    np.can_previous = false;
    assert!(!np.can(Transport::Previous) && np.can(Transport::Next));
}

#[test]
fn a_player_adds_the_strip_under_the_columns() {
    let vp = VolumePopup::new(&with_track(&[], track(true)));
    let l = lay(&vp);
    assert_eq!(
        l.panel,
        Rect::new(798, 634, 324, 418),
        "56 px taller, 300 inside for the title"
    );
    let st = l.strip.as_ref().expect("a strip");
    let foot = col(&l, 0).rect.bottom();
    assert_eq!(col(&l, 0).rect.x, 912, "master centred");
    assert_eq!(st.separator, Rect::new(810, foot + 10, 300, 2));
    assert_eq!(st.rect, Rect::new(810, foot + 22, 300, 34));
    assert_eq!(
        st.buttons,
        [
            Rect::new(1006, foot + 25, 32, 28),
            Rect::new(1042, foot + 25, 32, 28),
            Rect::new(1078, foot + 25, 32, 28),
        ]
    );
    assert_eq!(st.title, Rect::new(810, foot + 26, 188, 13));
    assert_eq!(st.artist, Some(Rect::new(810, foot + 39, 188, 13)));
    assert_eq!(
        st.rect.bottom() + LINK_GAP + ROW_H + MARGIN,
        l.panel.bottom()
    );
    let mut np = track(true);
    np.artist.clear();
    let vp = VolumePopup::new(&with_track(&[], np));
    let st = lay(&vp).strip.expect("a strip");
    assert_eq!(st.title.y, st.rect.y + 10, "a lone title is centred");
    assert_eq!(st.artist, None);
}

#[test]
fn under_a_scrollbar_the_strip_follows_it() {
    let apps: Vec<_> = (0..7).map(|i| app(&format!("p{i}"), 8)).collect();
    let vp = VolumePopup::new(&with_track(&apps, track(true)));
    let l = lay(&vp);
    let bar = l.bar.expect("a scrollbar");
    let st = l.strip.expect("a strip");
    assert_eq!(st.separator.y, bar.bottom() + 10);
    assert_eq!(
        st.rect.bottom() + LINK_GAP + ROW_H + MARGIN,
        l.panel.bottom()
    );
}

#[test]
fn the_settings_link_ends_the_panel_and_acts_on_release_enter_and_a_reader() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    let r = l.settings;
    assert_eq!(r.bottom() + MARGIN, l.panel.bottom(), "the panel's foot");
    assert_eq!(r.right() + MARGIN, l.panel.right(), "on the right");
    let (x, y) = mid(r);
    assert_eq!(hit(&vp, &l, x, y), Hit::Settings);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    assert_eq!(vp.focus, Focus::Settings);
    assert_eq!(vp.release(), Event::Settings);
    vp.press(&l, x, y);
    vp.motion(&l, x, y - 40);
    assert_eq!(vp.release(), Event::None, "let go off the link");
    for k in [form::Key::Enter, form::Key::Space] {
        assert_eq!(vp.key(&l, k), Event::Settings);
    }
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let draw_at = |vp: &VolumePopup| {
        let mut c = Canvas::new(1920, 1080);
        draw(&mut c, &theme, &text, vp, &l, crate::flyout::Backdrop::None);
        c
    };
    vp.leave();
    let idle = draw_at(&vp);
    vp.motion(&l, x, y);
    let under = idle.differing_rect(&draw_at(&vp));
    assert_eq!(under.height, 1, "a lit link underlines");
    assert!(r.x <= under.x && under.right() <= r.right());
    let mut tree = Tree::new(access::node(Role::Window, l.panel));
    vp.access(&l, &text, theme.fonts.size_px, &mut tree, access::ROOT);
    let link = tree.find(Role::Link, &settings()).expect("the link's node");
    assert!(
        tree.get(link)
            .unwrap()
            .supports_action(accesskit::Action::Click)
    );
}

#[test]
fn a_click_on_a_transport_button_acts_on_the_release() {
    let mut vp = VolumePopup::new(&with_track(&[], track(true)));
    let l = lay(&vp);
    let (x, y) = mid(l.strip.as_ref().unwrap().button(Transport::Next));
    assert_eq!(vp.press(&l, x, y), Event::Redraw, "shows pressed");
    assert_eq!(vp.focus, Focus::Media(Transport::Next));
    assert_eq!(vp.release(), Event::Media(Transport::Next));
    // Let go off the button: nothing happens, the button lets go.
    vp.press(&l, x, y);
    assert_eq!(vp.motion(&l, x, y - 30), Event::Redraw);
    assert_eq!(vp.release(), Event::None);
}

#[test]
fn a_greyed_transport_button_takes_nothing() {
    let mut np = track(false);
    np.can_previous = false;
    let mut vp = VolumePopup::new(&with_track(&[], np));
    let l = lay(&vp);
    let (x, y) = mid(l.strip.as_ref().unwrap().button(Transport::Previous));
    assert_eq!(hit(&vp, &l, x, y), Hit::Media(Transport::Previous));
    vp.press(&l, x, y);
    assert_eq!(vp.focus, Focus::Thumb(0), "the focus stays");
    assert_eq!(vp.release(), Event::None);
}

#[test]
fn tab_reaches_the_live_transport_buttons_and_enter_clicks() {
    let mut np = track(true);
    np.can_next = false;
    let mut vp = VolumePopup::new(&with_track(&[], np));
    let l = lay(&vp);
    let mut seen = Vec::new();
    for _ in 0..6 {
        vp.key(&l, form::Key::Tab { back: false });
        seen.push(vp.focus);
    }
    assert_eq!(
        seen,
        [
            Focus::Mute(0),
            Focus::Media(Transport::Previous),
            Focus::Media(Transport::PlayPause),
            Focus::Settings,
            Focus::Output,
            Focus::Input,
        ],
        "Next is greyed and no stop"
    );
    vp.focus = Focus::Media(Transport::PlayPause);
    assert_eq!(
        vp.key(&l, form::Key::Enter),
        Event::Media(Transport::PlayPause)
    );
    assert_eq!(
        vp.key(&l, form::Key::Space),
        Event::Media(Transport::PlayPause)
    );
}

#[test]
fn sync_follows_the_player_and_drops_a_button_that_greyed() {
    let mut vp = VolumePopup::new(&with_track(&[], track(true)));
    let l = lay(&vp);
    let (x, y) = mid(l.strip.as_ref().unwrap().button(Transport::Next));
    vp.press(&l, x, y);
    let mut np = track(true);
    np.title = "Next Song".into();
    np.can_next = false;
    vp.sync(&l, &with_track(&[], np.clone()));
    assert_eq!(vp.playing, Some(np));
    assert_eq!(vp.focus, Focus::Thumb(0));
    assert_eq!(vp.release(), Event::None, "the press ended");
    vp.focus = Focus::Media(Transport::Previous);
    vp.sync(&l, &mix(&[]));
    assert_eq!(vp.playing, None);
    assert_eq!(vp.focus, Focus::Thumb(0), "the strip went");
    assert!(lay(&vp).strip.is_none());
    assert_eq!(lay(&vp).panel.height, 362, "back to the bare panel");
}

/// The strip in Classic: the etched separator, the title and artist,
/// the raised buttons, and their glyphs. Play is 4 columns from 7
/// rows down to 1, centred: from (14, 10) in a 32x28 button. Pause is
/// two 2 px bars from (13, 10). A greyed Previous is etched, its 2 px bar
/// in shadow at (13, 10) with a hilight copy a pixel down and right.
#[test]
fn the_strip_draws_its_text_and_glyph_buttons_in_classic() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut np = track(false);
    np.can_previous = false;
    let vp = VolumePopup::new(&with_track(&[], np));
    let (c, l) = drawn(&theme, &vp);
    let st = l.strip.as_ref().unwrap();
    assert_eq!(
        c.get(st.separator.x + 5, st.separator.y),
        cs.button_shadow.argb()
    );
    assert_eq!(
        c.get(st.separator.x + 5, st.separator.y + 1),
        cs.button_hilight.argb()
    );
    assert!(inked(&c, st.title, cs.button_text.argb()) > 0, "the title");
    assert!(
        inked(&c, st.artist.unwrap(), cs.button_text.argb()) > 0,
        "the artist"
    );
    let ink = cs.button_text.argb();
    let face = cs.button_face.argb();
    let play = st.button(Transport::PlayPause);
    assert_eq!(c.get(play.x, play.y), cs.button_hilight.argb(), "raised");
    let (gx, gy) = (play.x + 14, play.y + 10);
    let column = |c: &Canvas, x: i32| (gy..gy + 7).filter(|&y| c.get(x, y) == ink).count();
    assert_eq!(
        (0..5).map(|k| column(&c, gx + k)).collect::<Vec<_>>(),
        [7, 5, 3, 1, 0],
        "Play points right"
    );
    assert_eq!(c.get(gx + 3, gy + 2), face);
    let prev = st.button(Transport::Previous);
    assert_eq!(c.get(prev.x + 13, prev.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(prev.x + 14, prev.y + 17), cs.button_hilight.argb());
    assert_eq!(inked(&c, prev, ink), 0, "greyed: no black ink");
    let next = st.button(Transport::Next);
    let (nx, ny) = (next.x + 13, next.y + 10);
    assert_eq!(
        (0..6)
            .map(|k| (ny..ny + 7).filter(|&y| c.get(nx + k, y) == ink).count())
            .collect::<Vec<_>>(),
        [7, 5, 3, 1, 7, 7],
        "Next: a triangle, then a 2 px bar"
    );

    let vp = VolumePopup::new(&with_track(&[], track(true)));
    let (c, l) = drawn(&theme, &vp);
    let play = l.strip.as_ref().unwrap().button(Transport::PlayPause);
    let (px0, py0) = (play.x + 13, play.y + 10);
    assert_eq!(
        (0..6)
            .map(|k| (py0..py0 + 7).filter(|&y| c.get(px0 + k, y) == ink).count())
            .collect::<Vec<_>>(),
        [7, 7, 0, 0, 7, 7],
        "Pause: two bars"
    );
}

#[test]
fn a_held_classic_transport_button_draws_pushed() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut vp = VolumePopup::new(&with_track(&[], track(false)));
    let l = lay(&vp);
    let play = l.strip.as_ref().unwrap().button(Transport::PlayPause);
    vp.press(&l, play.x + 5, play.y + 5);
    let (c, _) = drawn(&theme, &vp);
    assert_eq!(
        c.get(play.x, play.y),
        cs.window_frame.argb(),
        "pushed frame"
    );
    let ink = cs.button_text.argb();
    assert_eq!(
        c.get(play.x + 15, play.y + 11),
        ink,
        "the glyph moved a pixel"
    );
    assert_eq!(c.get(play.x + 15, play.y + 17), ink);
    assert_ne!(c.get(play.x + 14, play.y + 10), ink);
}

#[test]
fn blue_and_glass_draw_the_strip_buttons_in_their_own_art() {
    let mut np = track(true);
    np.can_next = false;
    let vp = VolumePopup::new(&with_track(&[], np));
    let (cc, cl) = drawn(&Theme::default(), &vp);
    let pixels = |c: &Canvas, r: Rect| {
        (r.x..r.right())
            .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect::<Vec<_>>()
    };
    let cst = cl.strip.as_ref().unwrap();
    for look in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(look);
        let (c, l) = drawn(&theme, &vp);
        let st = l.strip.as_ref().unwrap();
        let up = if look == Interface::Glass { 6 } else { 0 };
        assert_eq!(
            st.buttons,
            cst.buttons
                .map(|b| Rect::new(b.x, b.y - up, b.width, b.height)),
            "{look:?}: the same geometry, 6 px higher under Glass"
        );
        let ink = theme.colors.button_text.argb();
        for t in Transport::ALL {
            let r = st.button(t);
            assert_ne!(
                pixels(&c, r),
                pixels(&cc, cst.button(t)),
                "{look:?}: {t:?} wears its own art"
            );
            let glyph = Rect::new(r.x + 13, r.y + 10, 6, 7);
            let inked_glyph = inked(&c, glyph, ink);
            if t == Transport::Next {
                assert_eq!(inked_glyph, 0, "{look:?}: greyed Next is not inked");
            } else {
                assert!(inked_glyph >= 28, "{look:?}: {t:?}'s glyph is inked");
            }
        }
        let title = st.title;
        let text_ink = theme.colors.button_text;
        assert!(
            (title.y..title.bottom())
                .any(|y| (title.x..title.right()).any(|x| crate::pins::inks(c.get(x, y), text_ink))),
            "{look:?}: the title is drawn"
        );
    }
}

#[test]
fn access_has_the_track_and_its_buttons() {
    let mut np = track(true);
    np.title = "Tom & Jerry".into();
    np.can_previous = false;
    let mut vp = VolumePopup::new(&with_track(&[], np));
    let l = lay(&vp);
    let (tree, _) = accessed(&vp, &l);
    let g = tree
        .find(Role::Group, &now_playing())
        .expect("a Now Playing group");
    let kids = tree
        .get(g)
        .map(|n| n.children().to_vec())
        .unwrap_or_default();
    let got: Vec<_> = kids
        .iter()
        .filter_map(|&k| tree.get(k))
        .map(|n| {
            (
                n.role(),
                n.label().or(n.value()).unwrap_or("").to_string(),
                n.is_disabled(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (Role::Label, "Tom & Jerry".into(), false),
            (Role::Label, "The Band".into(), false),
            (Role::Button, "Previous".into(), true),
            (Role::Button, "Pause".into(), false),
            (Role::Button, "Next".into(), false),
        ]
    );
    vp.focus = Focus::Media(Transport::Next);
    let (tree, focus) = accessed(&vp, &l);
    assert_eq!(tree.get(focus).and_then(|n| n.label()), Some("Next"));
}

#[test]
fn a_muted_column_greys_its_level_and_thumb_and_crosses_its_speaker() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut muted = app("mpv", 16);
    muted.mute = true;
    let vp = VolumePopup::new(&mix(&[app("firefox", 16), muted]));
    let (c, l) = drawn(&theme, &vp);
    let ink = cs.button_text.argb();
    let (on, off) = (col(&l, 1), col(&l, 2));
    assert!(inked(&c, on.level, ink) > 0, "80% in black");
    assert_eq!(inked(&c, off.level, ink), 0, "a muted level greys");
    let thumb = |r: Rect| inked(&c, r.inset(2), cs.button_hilight.argb());
    assert_eq!(thumb(on.track.thumb), 0, "a plain face");
    assert!(thumb(off.track.thumb) > 0, "a muted thumb is speckled");
    let glyph = |cl: &ColumnLayout| {
        let r = cl.mute;
        (r.x..r.right())
            .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect::<Vec<_>>()
    };
    assert_ne!(
        glyph(on),
        glyph(off),
        "the speaker and the crossed one differ"
    );
    assert!(
        inked(&c, off.mute, ink) > 0,
        "a muted speaker is still black"
    );
}

#[test]
fn a_level_reads_in_percent() {
    let vp = VolumePopup::new(&mix(&[app("mpv", 13)]));
    let l = lay(&vp);
    let (tree, _) = accessed(&vp, &l);
    let levels: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::Label && n.bounds().is_some())
        .filter_map(|(_, n)| n.value().map(str::to_string))
        .filter(|v| v.ends_with('%'))
        .collect();
    assert_eq!(levels, ["50%", "65%"]);
}

#[test]
fn the_speaker_button_is_a_toggle_named_mute() {
    let mut a = app("mpv", 8);
    a.mute = true;
    let vp = VolumePopup::new(&mix(&[a]));
    let l = lay(&vp);
    let (tree, _) = accessed(&vp, &l);
    let toggled: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(&mute()))
        .map(|(_, n)| n.toggled())
        .collect();
    assert_eq!(
        toggled,
        [
            Some(accesskit::Toggled::False),
            Some(accesskit::Toggled::True)
        ]
    );
}

#[test]
fn at_200_percent_the_parts_thumbs_and_icons_grow() {
    let theme = Theme::default().with_form_text(200);
    let mut a = app("mpv", 8);
    a.icon = Some(Canvas::new(64, 64));
    let vp = VolumePopup::new(&one_output(&[a]));
    let l = lay_with(&vp, &theme, (960, 1052));
    let one = lay(&vp);
    let (c, c1) = (col(&l, 1), col(&one, 1));
    assert_eq!(c.rect.width, 192);
    assert_eq!(c.rect.height, 494);
    assert_eq!(c.track.channel.height, 280);
    assert_eq!((c.mute.width, c.mute.height), (60, 52));
    assert_eq!(
        c.icon,
        Some(Rect::new(c.rect.x + 64, c.rect.y, 64, 64)),
        "the icon fills its grown row"
    );
    assert_eq!(icon_px(theme.text), 64);
    let size = |r: Rect| (r.width, r.height);
    let (w, h) = size(c1.track.thumb);
    assert_eq!(size(c.track.thumb), (2 * w, 2 * h));
    assert_eq!(c.track.bounds.width, 2 * c1.track.bounds.width);
    assert_eq!(l.output.field.width, 300, "the narrowest combo, doubled");
    assert_eq!(l.output.row_h, 2 * one.output.row_h);
    assert_eq!(l.bar, None);
}

#[test]
fn at_200_percent_the_mute_buttons_speaker_grows_with_the_button() {
    crate::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let vp = VolumePopup::new(&one_output(&[app("mpv", 8)]));
        let glyph = |theme: &Theme| {
            let (c, l) = drawn(theme, &vp);
            let mute = col(&l, 0).mute;
            dark_box(&c, mute.inset(4)).expect("the speaker is inked")
        };
        let (one, two) = (
            glyph(&theme_for(i)),
            glyph(&theme_for(i).with_form_text(200)),
        );
        assert!(
            two.width >= 2 * one.width - 2 && two.height >= 2 * one.height - 2,
            "{i:?}: the speaker at 200% is {two:?}, twice its 100% {one:?}"
        );
    }
}

#[test]
fn at_200_percent_on_a_720_line_screen_the_trackbars_give_up_height_and_the_panel_ends_on_the_taskbar()
 {
    let theme = theme_for(Interface::Glass).with_form_text(200);
    let text = TextRenderer::load(&theme.fonts);
    let vp = VolumePopup::new(&one_output(&[app("mpv", 8)]));
    let (screen, taskbar_top) = (Rect::new(0, 0, 1280, 720), 676);
    let tall = layout(
        &vp,
        &theme,
        &text,
        (1100, 1036),
        Edge::Bottom,
        Rect::new(0, 0, 1280, 1080),
    );
    let l = layout(
        &vp,
        &theme,
        &text,
        (1100, taskbar_top),
        Edge::Bottom,
        screen,
    );
    assert_eq!(
        l.panel.bottom(),
        taskbar_top,
        "the panel ends on the taskbar"
    );
    assert!(l.panel.y >= 0, "and starts on the screen: {:?}", l.panel);
    let (short, whole) = (col(&l, 0).track.bounds, col(&tall, 0).track.bounds);
    assert_eq!(
        short.height,
        whole.height - (tall.panel.height - l.panel.height)
    );
    assert!(col(&l, 0).mute.bottom() <= col(&l, 0).rect.bottom());
    assert!(l.settings.bottom() <= l.panel.bottom());
    let from_top = layout(&vp, &theme, &text, (1100, 44), Edge::Top, screen);
    assert_eq!(from_top.panel.y, 44, "under a top bar");
    assert!(from_top.panel.bottom() <= 720, "{:?}", from_top.panel);
}

use crate::pins::fnv;

/// Two programs with their output combos, the second muted, the focus ring on the first's thumb, at scale 1 and 2.
#[test]
fn the_popup_is_pinned_in_each_look_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut muted = app("mpv", 8);
    muted.mute = true;
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 16), muted]));
    vp.focus = Focus::Thumb(1);
    vp.cues = true;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = theme_for(look);
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = Theme {
                look: base.look.at_scale(s),
                ..base.clone()
            };
            let bounds = Rect::new(0, 0, 480, 380);
            let l = layout(&vp, &theme, &text, (240, 376), Edge::Bottom, bounds);
            let mut c = Canvas::with_scale(480, 380, s);
            draw(
                &mut c,
                &theme,
                &text,
                &vp,
                &l,
                crate::flyout::Backdrop::None,
            );
            got.push((format!("{look:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/volume_popup", &got);
}

/// The panel drawn over the compositor's glass in Glass light and dark, at scale 1 and 2: its
/// border lets the glass through where it is opaque over no backdrop.
#[test]
fn the_popup_over_glass_is_pinned_light_and_dark_at_scale_1_and_2() {
    use crate::flyout::Backdrop;
    crate::pins::fonts();
    let vp = VolumePopup::new(&mix(&[app("firefox", 16)]));
    let mut got = Vec::new();
    for dark in [false, true] {
        let settings = crate::glass::Settings::default();
        let base = crate::interfaces::theme_with(
            Interface::Glass,
            crate::blue::Variant::Blue,
            dark,
            &settings,
        );
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = Theme {
                look: base.look.at_scale(s),
                ..base.clone()
            };
            let bounds = Rect::new(0, 0, 360, 380);
            let l = layout(&vp, &theme, &text, (180, 376), Edge::Bottom, bounds);
            let alpha = |under| {
                let mut c = Canvas::with_scale(360, 380, s);
                draw(&mut c, &theme, &text, &vp, &l, under);
                let (x, y) = (l.panel.x + 2, l.panel.y + l.panel.height / 2);
                (c.get(x, y) >> 24, c)
            };
            let (clear, c) = alpha(Backdrop::Blurred);
            assert!(clear < 255, "dark {dark} @{s}: the border is translucent");
            assert_eq!(alpha(Backdrop::None).0, 255, "dark {dark} @{s}: opaque");
            let mode = if dark { "dark" } else { "light" };
            got.push((format!("{mode} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/volume_popup_blurred", &got);
}

#[test]
fn beside_a_side_bar_the_panel_stands_off_its_edge_level_with_the_icon() {
    let vp = VolumePopup::new(&mix(&[]));
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let screen = Rect::new(0, 0, 1920, 1080);
    let left = layout(&vp, &theme, &text, (60, 500), Edge::Left, screen);
    assert_eq!(
        left.panel,
        Rect::new(60, 500 - 181, 234, 362),
        "its left edge on the bar's, centred on the icon"
    );
    let right = layout(&vp, &theme, &text, (1860, 1050), Edge::Right, screen);
    assert_eq!(
        right.panel,
        Rect::new(1860 - 234, 1080 - 362, 234, 362),
        "its right edge on the bar's, kept above the output's foot"
    );
}

fn one_output(apps: &[AppLevel]) -> Mix {
    Mix {
        outputs: vec!["Speakers".into()],
        ..mix(apps)
    }
}

#[test]
fn with_two_outputs_a_program_column_ends_in_its_output_combo() {
    let mut on_headphones = app("mpv", 8);
    on_headphones.output = Some(1);
    let vp = VolumePopup::new(&mix(&[app("firefox", 16), on_headphones]));
    let l = lay(&vp);
    assert!(vp.columns[0].output.is_none(), "master has none");
    let rows = |i: usize| {
        let c = vp.columns[i].output.as_ref().expect("a combo");
        let texts: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
        (texts, c.selected)
    };
    assert_eq!(rows(1), (vec![&default(), "Speakers", "Headphones"], 0));
    assert_eq!(rows(2).1, 2, "mpv plays to Headphones");
    let cl = col(&l, 1);
    let field = cl.output.as_ref().expect("laid out").field;
    assert_eq!(
        field,
        Rect::new(cl.rect.x + 4, cl.mute.bottom() + 8, COL_W - 8, COMBO_H)
    );
    assert_eq!(cl.rect.bottom(), field.bottom(), "the column ends with it");

    let single = VolumePopup::new(&one_output(&[app("firefox", 16)]));
    assert!(single.columns[1].output.is_none(), "one output, no combo");
    let ls = lay(&single);
    assert_eq!(
        l.panel.height - ls.panel.height,
        8 + COMBO_H,
        "the combo's row adds its height"
    );
}

#[test]
fn a_device_list_runs_past_its_combo_as_wide_as_its_longest_name() {
    let long =
        "Integrated-High-Definition-Audio-Controller-Speaker-and-Headphones-on-the-Rear-Panel";
    let mut m = mix(&[]);
    m.outputs = vec!["Speakers".into(), long.into()];
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let (x, y) = mid(l.output.drop);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    vp.release();
    let l = lay(&vp);
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let dialog = text.dialog(crate::text::DialogFont::ShellDlg);
    let need = 1 + 2 + dialog.measure(long, false, theme.fonts.size_px) + 3;
    assert!(
        l.output.field.width < need,
        "the field ends the name in an ellipsis"
    );
    assert_eq!(l.output.list.width, need, "the list shows it whole");
    assert!(
        l.output.list.x >= 0 && l.output.list.right() <= 1920,
        "inside the screen"
    );
    let row = l.output.list.y + 1 + l.output.row_h + 2;
    assert_eq!(
        vp.press(&l, l.output.list.right() - 4, row),
        Event::Default(Dir::Output, 1),
        "its far end picks the row"
    );
}

#[test]
fn a_program_output_list_opens_above_its_combo_inside_the_screen() {
    let mut m = mix(&[app("firefox", 16), app("mpv", 8)]);
    m.outputs = vec![
        "Speakers".into(),
        "Built-in Audio Analog Stereo Headphones".into(),
    ];
    let mut vp = VolumePopup::new(&m);
    let l = lay(&vp);
    let (x, y) = mid(col(&l, 2).output.as_ref().unwrap().drop);
    assert_eq!(vp.press(&l, x, y), Event::Redraw);
    vp.release();
    assert_eq!(vp.focus, Focus::Device(2));
    let l = lay(&vp);
    let ol = col(&l, 2).output.as_ref().unwrap();
    assert_eq!(ol.list.bottom(), ol.field.y);
    assert!(ol.list.width > ol.field.width, "widened to its rows");
    assert!(ol.list.x >= 0 && ol.list.right() <= 1920);
    let row = ol.list.y + 1 + 2 * ol.row_h + 2;
    assert_eq!(
        vp.press(&l, ol.list.x + 10, row),
        Event::AppOutput("mpv".into(), Some(1))
    );
    assert!(vp.columns[2].output.as_ref().unwrap().open.is_none());
}

#[test]
fn a_program_output_list_scrolled_out_of_view_closes() {
    let apps: Vec<_> = (0..8).map(|i| app(&format!("p{i}"), 10)).collect();
    let mut vp = VolumePopup::new(&mix(&apps));
    let l = lay(&vp);
    vp.focus = Focus::Device(2);
    vp.key(&l, form::Key::Drop);
    assert_eq!(vp.open_list(), Some(Pick::App(2)));
    let l = lay(&vp);
    let (x, y) = mid(l.bar.unwrap());
    assert_eq!(vp.scroll(&l, x, y, WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.open_list(), Some(Pick::App(2)), "its column still shows");
    let l = lay(&vp);
    assert_eq!(vp.scroll(&l, x, y, WHEEL_ROWS), Event::Redraw);
    assert_eq!(vp.first, 2);
    assert_eq!(vp.open_list(), None, "its column scrolled out");
    let l = lay(&vp);
    assert_eq!(
        vp.key(&l, form::Key::Down),
        Event::AppOutput("p1".into(), Some(0)),
        "the key picks on the closed combo it scrolls back to"
    );
}

#[test]
fn keys_on_a_program_output_pick_at_once_and_default_follows_the_default() {
    let mut a = app("mpv", 8);
    a.output = Some(0);
    let mut vp = VolumePopup::new(&mix(&[a]));
    let l = lay(&vp);
    vp.focus = Focus::Device(1);
    assert_eq!(
        vp.key(&l, form::Key::Down),
        Event::AppOutput("mpv".into(), Some(1))
    );
    assert_eq!(
        vp.key(&l, form::Key::Home),
        Event::AppOutput("mpv".into(), None)
    );
    vp.key(&l, form::Key::Drop);
    assert_eq!(vp.open_list(), Some(Pick::App(1)));
    vp.key(&l, form::Key::Down);
    assert_eq!(
        vp.key(&l, form::Key::Enter),
        Event::AppOutput("mpv".into(), Some(0))
    );
}

#[test]
fn sync_keeps_a_program_output_list_open_until_its_rows_change() {
    let mut vp = VolumePopup::new(&mix(&[app("firefox", 16), app("mpv", 8)]));
    let l = lay(&vp);
    vp.focus = Focus::Device(2);
    vp.key(&l, form::Key::Drop);
    // firefox leaves: mpv moves to column 1 with its list still open.
    vp.sync(&l, &mix(&[app("mpv", 8)]));
    assert_eq!(vp.focus, Focus::Device(1));
    assert_eq!(vp.open_list(), Some(Pick::App(1)));
    let mut more = mix(&[app("mpv", 8)]);
    more.outputs.push("HDMI".into());
    vp.sync(&l, &more);
    assert_eq!(vp.open_list(), None, "new rows close it");
    vp.sync(&l, &one_output(&[app("mpv", 8)]));
    assert_eq!(vp.focus, Focus::Thumb(1), "the combo went");
}

#[test]
fn access_names_a_programs_output_combo() {
    let mut vp = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let l = lay(&vp);
    vp.focus = Focus::Device(1);
    let (tree, focus) = accessed(&vp, &l);
    let g = tree.find(Role::Group, "mpv").expect("mpv's group");
    let combo = Tree::id_of(g, "output");
    assert_eq!(focus, combo);
    let n = tree.get(combo).expect("the combo node");
    assert_eq!(n.role(), Role::ComboBox);
    assert_eq!(n.label(), Some("Output"));
}

/// DejaVu Sans' line at 22 px is taller than a 13 px row at scale 2: the rows draw its
/// descenders whole.
#[test]
fn a_face_taller_than_its_row_keeps_its_descenders_at_scale_2() {
    let cuts = crate::pins::without_tahoma(|| {
        let ((), cuts) = crate::pins::clipped_ink(|| {
            let theme = Theme::default();
            let theme = Theme {
                look: theme.look.at_scale(2),
                ..theme
            };
            let text = TextRenderer::load(&theme.fonts);
            let vp = VolumePopup::new(&with_track(&[app("mpv", 4)], track(true)));
            let mut c = Canvas::with_scale(950, 880, 2);
            let lay = layout(&vp, &theme, &text, (475, 870), Edge::Bottom, c.bounds());
            draw(
                &mut c,
                &theme,
                &text,
                &vp,
                &lay,
                crate::flyout::Backdrop::None,
            );
        });
        cuts
    });
    let cut: Vec<&str> = cuts.iter().map(|c| c.text.as_str()).collect();
    assert!(cut.is_empty(), "cut: {cut:?}");
}

#[test]
fn a_volume_slider_reads_its_level_in_percent() {
    let vp = VolumePopup::new(&master(11, false, true));
    let l = lay(&vp);
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut tree = Tree::new(access::node(Role::Window, l.panel));
    vp.access(&l, &text, theme.fonts.size_px, &mut tree, access::ROOT);
    let (_, slider) = tree
        .nodes()
        .find(|(_, n)| n.role() == Role::Slider)
        .expect("the slider");
    assert_eq!(slider.value(), Some("55%"));
    assert_eq!(slider.numeric_value(), Some(55.0));
    assert_eq!(slider.min_numeric_value(), Some(0.0));
    assert_eq!(slider.max_numeric_value(), Some(100.0));
    assert_eq!(slider.numeric_value_step(), Some(5.0));
}

#[test]
fn a_boosted_volume_slider_runs_to_150_percent() {
    let vp = VolumePopup::new(&Mix {
        boost: true,
        ..master(30, false, true)
    });
    let l = lay(&vp);
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut tree = Tree::new(access::node(Role::Window, l.panel));
    vp.access(&l, &text, theme.fonts.size_px, &mut tree, access::ROOT);
    let (_, slider) = tree
        .nodes()
        .find(|(_, n)| n.role() == Role::Slider)
        .expect("the slider");
    assert_eq!(slider.value(), Some("150%"));
    assert_eq!(slider.numeric_value(), Some(150.0));
    assert_eq!(slider.max_numeric_value(), Some(150.0));
}

fn metered(apps: &[AppLevel]) -> Mix {
    Mix {
        metered: true,
        ..mix(apps)
    }
}

#[test]
fn a_metered_column_centres_its_trackbar_and_a_meter_as_tall_as_the_channel() {
    let plain = VolumePopup::new(&mix(&[app("mpv", 8)]));
    let vp = VolumePopup::new(&metered(&[app("mpv", 8)]));
    let (p, m) = (lay(&plain), lay(&vp));
    for i in 0..2 {
        let (a, b) = (col(&p, i), col(&m, i));
        assert_eq!(a.meter, None, "unmetered: no meter");
        let r = b.meter.expect("metered: a meter");
        let ch = b.track.channel;
        assert_eq!((r.y, r.height), (ch.y, ch.height), "as tall as the channel");
        assert_eq!(r.width, peakmeter::WIDTH);
        assert_eq!(
            r.x,
            b.track.bounds.right() + METER_GAP,
            "right of the trackbar"
        );
        let (left, right) = (b.track.bounds.x - b.rect.x, b.rect.right() - r.right());
        assert!(
            (left - right).abs() <= 1,
            "the pair centred: {left} {right}"
        );
        assert_eq!(
            b.track.bounds.x,
            a.track.bounds.x - (METER_GAP + peakmeter::WIDTH) / 2
        );
    }
}

#[test]
fn feeding_moves_the_shown_meters_and_they_rest_on_a_steady_level() {
    let apps: Vec<AppLevel> = (0..8).map(|i| app(&format!("p{i}"), 8)).collect();
    let mut vp = VolumePopup::new(&metered(&apps));
    vp.first = 2;
    let t = Instant::now();
    let fed = std::cell::RefCell::new(Vec::new());
    let level = |k: Option<&str>| {
        fed.borrow_mut().push(k.map(str::to_string));
        (k != Some("p3")).then_some(0.5)
    };
    assert!(vp.feed(t, level));
    let shown: Vec<_> = vp.shown().map(|c| c.key.clone()).collect();
    assert_eq!(*fed.borrow(), shown, "only master and the programs in view");
    assert_eq!(shown.len(), 1 + MAX_SHOWN);
    assert_eq!(shown[1].as_deref(), Some("p2"));
    let level_of = |vp: &VolumePopup, i: usize| vp.columns[i].meter.unwrap().meter(true).level;
    assert_eq!(level_of(&vp, 3), 0.5);
    assert_eq!(level_of(&vp, 4), 0.0, "a column with no level reads silent");
    assert_eq!(level_of(&vp, 1), 0.0, "a program out of view is not fed");
    assert!(!vp.metering(), "at rest on the levels just read");
    vp.feed(t + Duration::from_millis(50), |_| Some(0.1));
    assert!(vp.metering(), "falling toward a quieter level");
    vp.feed(t + Duration::from_secs(5), |_| Some(0.1));
    assert!(!vp.metering());
    assert!(
        !vp.feed(t + Duration::from_secs(6), |_| Some(0.1)),
        "unchanged"
    );
}

#[test]
fn sync_keeps_a_programs_meter_and_a_new_one_starts_silent() {
    let mut vp = VolumePopup::new(&metered(&[app("mpv", 8)]));
    let t = Instant::now();
    vp.feed(t, |_| Some(0.7));
    vp.sync(&lay(&vp), &metered(&[app("firefox", 4), app("mpv", 8)]));
    let level = |i: usize| vp.columns[i].meter.unwrap().meter(true).level;
    assert_eq!((level(0), level(1), level(2)), (0.7, 0.0, 0.7));
    vp.sync(&lay(&vp), &mix(&[app("mpv", 8)]));
    assert!(
        vp.columns.iter().all(|c| c.meter.is_none()),
        "metering stopped"
    );
}

#[test]
fn a_moving_meter_asks_for_the_next_frame_and_a_resting_one_does_not() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut vp = VolumePopup::new(&metered(&[app("mpv", 8)]));
    let l = lay(&vp);
    let t = Instant::now();
    let asked = |vp: &VolumePopup| {
        let mut c = Canvas::new(1920, 1080);
        c.set_clock(Some(Duration::ZERO));
        draw(&mut c, &theme, &text, vp, &l, crate::flyout::Backdrop::None);
        c.take_frame_ask().map(|a| a.rects)
    };
    vp.feed(t, |_| Some(0.6));
    assert_eq!(asked(&vp), None, "resting");
    vp.feed(t + Duration::from_millis(20), |k| k.map(|_| 0.6));
    let r = asked(&vp).expect("master falls");
    assert_eq!(r, vec![col(&l, 0).meter.unwrap()], "master's meter alone");
}

#[test]
fn access_reads_each_columns_level_and_a_muted_one_is_greyed() {
    let mut muted = app("mpv", 8);
    muted.mute = true;
    let mut vp = VolumePopup::new(&metered(&[app("firefox", 8), muted]));
    vp.feed(Instant::now(), |_| Some(0.42));
    let l = lay(&vp);
    let (tree, _) = accessed(&vp, &l);
    for (name, greyed) in [
        (volume(), false),
        ("firefox".into(), false),
        ("mpv".into(), true),
    ] {
        let g = tree.find(Role::Group, &name).expect("a group per column");
        let meter = (tree.get(g).unwrap().children().iter())
            .find(|&&k| tree.get(k).map(|n| n.role()) == Some(Role::Meter))
            .and_then(|&k| tree.get(k))
            .unwrap_or_else(|| panic!("{name}: a meter"));
        assert_eq!(meter.numeric_value(), Some(40.0), "{name}: 5 % steps");
        assert_eq!(meter.is_disabled(), greyed, "{name}");
    }
}

/// Master and two programs metered, the second muted, each fallen from a held peak, at scale 1
/// and 2.
#[test]
fn the_metered_popup_is_pinned_in_each_look_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut muted = app("mpv", 8);
    muted.mute = true;
    let mut vp = VolumePopup::new(&metered(&[app("firefox", 16), muted]));
    let t = Instant::now();
    vp.feed(t, |k| Some(if k.is_none() { 0.9 } else { 0.7 }));
    vp.feed(t + Duration::from_millis(400), |_| Some(0.35));
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = theme_for(look);
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = Theme {
                look: base.look.at_scale(s),
                ..base.clone()
            };
            let bounds = Rect::new(0, 0, 480, 380);
            let l = layout(&vp, &theme, &text, (240, 376), Edge::Bottom, bounds);
            let mut c = Canvas::with_scale(480, 380, s);
            draw(
                &mut c,
                &theme,
                &text,
                &vp,
                &l,
                crate::flyout::Backdrop::None,
            );
            got.push((format!("{look:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/volume_popup_meters", &got);
}

#[test]
fn a_meters_only_redraw_matches_a_whole_draw_and_damages_only_the_lights() {
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = theme_for(look);
        let mut muted = app("mpv", 8);
        muted.mute = true;
        let mut vp = VolumePopup::new(&metered(&[app("firefox", 16), muted]));
        let t = Instant::now();
        vp.feed(t, |_| Some(0.8));
        let (mut c, l) = drawn(&theme, &vp);
        vp.feed(t + Duration::from_millis(300), |_| Some(0.2));
        assert!(draw_meters(&mut c, &theme, &vp, &l));
        let damage = c.take_damage().expect("the lights alone");
        let lights: Vec<Rect> = (0..3).map(|i| col(&l, i).meter.unwrap().inset(2)).collect();
        assert_eq!(damage, lights, "{look:?}");
        let (whole, _) = drawn(&theme, &vp);
        assert!(c.pixels == whole.pixels, "{look:?}: the same pixels");
    }
}

#[test]
fn a_meters_only_redraw_refuses_while_a_list_lies_over_the_columns() {
    let theme = Theme::default();
    let mut m = metered(&[app("firefox", 16)]);
    m.outputs = (1..=6).map(|i| format!("Output {i}")).collect();
    let mut vp = VolumePopup::new(&m);
    let t = Instant::now();
    vp.feed(t, |_| Some(0.8));
    vp.columns[1].output.as_mut().unwrap().toggle();
    assert!(vp.open_list().is_some());
    let (mut c, l) = drawn(&theme, &vp);
    let list = l.columns[1].as_ref().unwrap().output.as_ref().unwrap().list;
    let meter = col(&l, 1).meter.unwrap();
    assert!(
        list.intersects(meter),
        "the program's list covers its meter's foot"
    );
    let before = c.pixels.clone();
    vp.feed(t + Duration::from_millis(300), |_| Some(0.2));
    assert!(!draw_meters(&mut c, &theme, &vp, &l), "refused");
    assert!(
        c.take_damage().is_none() && c.pixels == before,
        "nothing drawn"
    );
}

#[test]
fn the_popup_is_silent_once_every_shown_meter_rests_at_zero() {
    let mut vp = VolumePopup::new(&metered(&[app("firefox", 16)]));
    assert!(vp.silent());
    let t = Instant::now();
    vp.feed(t, |k| k.map(|_| 0.5));
    assert!(!vp.silent());
    assert!(vp.reread(), "the program's level moved a step");
    assert!(!vp.reread(), "read once");
    vp.feed(t + Duration::from_secs(5), |_| Some(0.0));
    assert!(vp.silent());
}

/// Master's speaker as a symbolic theme icon on each Blue dark twin, at scale 1 and 2: it takes
/// the labels' ink and reads on the panel.
#[test]
fn a_dark_speaker_glyph_reads_on_every_blue_twin() {
    use crate::icon::testing::{dark_glyph, drawn_contrast};
    let mut got = Vec::new();
    for v in crate::blue::Variant::ALL {
        let base = crate::interfaces::blue_theme_in(v, true);
        let text = TextRenderer::stub(base.fonts.size_px, |_| 6);
        for s in [1, 2] {
            let theme = Theme {
                look: base.look.at_scale(s),
                ..base.clone()
            };
            let paint = |icon: Option<Canvas>| {
                let mut m = mix(&[]);
                m.master.icon = icon;
                let vp = VolumePopup::new(&m);
                let bounds = Rect::new(0, 0, 480, 380);
                let l = layout(&vp, &theme, &text, (240, 376), Edge::Bottom, bounds);
                let mut c = Canvas::with_scale(480, 380, s);
                draw(
                    &mut c,
                    &theme,
                    &text,
                    &vp,
                    &l,
                    crate::flyout::Backdrop::None,
                );
                c
            };
            let (before, after) = (paint(None), paint(Some(dark_glyph(32 * s, s))));
            let k = drawn_contrast(&before, &after);
            assert!(k >= 3.0, "{v:?} @{s}: the speaker reads at {k:.2}:1");
            got.push((format!("{v:?} @{s}"), fnv(&after)));
        }
    }
    crate::pins::check("controls/volume_popup_dark_glyph", &got);
}

#[test]
fn accented_capitals_keep_their_ink_in_names_the_master_label_and_the_track() {
    let mut a = app("firefox", 16);
    a.label = "Ünnepi Őr".into();
    let mut b = app("mpv", 8);
    b.label = "Őszi Éva".into();
    let np = NowPlaying {
        title: "Őszi Ária".into(),
        artist: "Éva".into(),
        ..track(true)
    };
    let mut m = with_track(&[a, b], np);
    m.outputs = vec!["Ünnepi Őr".into()];
    let mut vp = VolumePopup::new(&m);
    let master = vp.columns.iter_mut().find(|c| c.key.is_none());
    master.expect("the master column").label = "&Őszi".into();
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass].map(|i| (i, theme_for(i)));
    let got = crate::pins::keeps_tall_ink(&looks, |base, s| {
        let text = TextRenderer::load(&base.fonts);
        let theme = Theme {
            look: base.look.at_scale(s),
            ..base.clone()
        };
        let bounds = Rect::new(0, 0, 960, 760);
        let l = layout(&vp, &theme, &text, (480, 756), Edge::Bottom, bounds);
        let mut c = Canvas::with_scale(960, 760, s);
        draw(
            &mut c,
            &theme,
            &text,
            &vp,
            &l,
            crate::flyout::Backdrop::None,
        );
        c
    });
    crate::pins::check("controls/volume_popup_accents", &got);
}
