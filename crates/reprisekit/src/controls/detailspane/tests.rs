use super::*;
use crate::interface::Interface;
use crate::interfaces::{theme_for, theme_with};
use crate::theme::{Color, FontConfig, Theme};

const PANE: Rect = Rect::new(0, 0, 640, HEIGHT);

fn file() -> Facts {
    Facts {
        icon: None,
        title: "notes.txt".into(),
        subtitle: "Text Document".into(),
        rows: vec![
            ("Date modified:".into(), "11/28/2026 9:41 AM".into()),
            ("Size:".into(), "4.2 KB".into()),
            ("Date created:".into(), "11/02/2026 3:15 PM".into()),
            ("Dimensions:".into(), "640 x 480".into()),
        ],
    }
}

fn pane(facts: Facts) -> DetailsPane {
    DetailsPane { facts }
}

fn text() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

fn glass_cm() -> ControlMetrics {
    theme_for(Interface::Glass).controls()
}

#[test]
fn facts_flow_down_columns_with_names_right_aligned() {
    let lay = layout(&pane(file()), &text(), 12, PANE, &glass_cm());
    assert_eq!((lay.icon.width, lay.icon.height), (ICON, ICON));
    assert_eq!(
        lay.icon.y,
        (HEIGHT - ICON) / 2,
        "the icon centred down the pane"
    );
    assert_eq!(lay.rows.len(), 4);
    let (a, b, d) = (lay.rows[0], lay.rows[1], lay.rows[3]);
    assert_eq!(a.name.right(), b.name.right(), "names end together");
    assert_eq!(a.value.x, b.value.x, "values start together");
    assert_eq!(b.value.y - a.value.y, LINE_H);
    assert!(a.name.x > lay.title.right(), "past the title's column");
    assert_eq!(d.name.y, a.name.y, "the fourth fact opens a second column");
    assert!(d.name.x > a.value.right());
}

#[test]
fn a_column_that_would_pass_the_right_edge_is_left_out() {
    let narrow = Rect::new(0, 0, 330, HEIGHT);
    let lay = layout(&pane(file()), &text(), 12, narrow, &glass_cm());
    assert!(lay.rows.len() < 4, "{} facts", lay.rows.len());
    assert!(lay.rows.iter().all(|r| r.value.right() <= narrow.right()));
}

#[test]
fn a_long_value_is_cut_so_the_columns_after_it_show() {
    let pane_r = Rect::new(0, 0, 712, HEIGHT);
    let mut long = file();
    let title = "The water cycle: evaporation, condensation and the long way back to the sea";
    long.rows.insert(0, ("Title:".into(), title.into()));
    let dates = layout(&pane(file()), &text(), 12, pane_r, &glass_cm()).rows[0].value;
    let lay = layout(&pane(long.clone()), &text(), 12, pane_r, &glass_cm());
    assert_eq!(lay.rows.len(), 5);
    assert!(lay.rows.iter().all(|r| r.value.right() <= pane_r.right()));
    assert!(lay.rows[1].value.width >= dates.width, "a date stays whole");
    let wide = Rect::new(0, 0, 1600, HEIGHT);
    let lay = layout(&pane(long), &text(), 12, wide, &glass_cm());
    assert_eq!(lay.rows[0].value.width, text().measure(title, false, 12));
}

#[test]
fn nothing_but_a_title_lays_no_subtitle_or_facts() {
    let f = Facts {
        title: "11 items".into(),
        ..Facts::default()
    };
    let lay = layout(&pane(f), &text(), 12, PANE, &glass_cm());
    assert_eq!(lay.subtitle, None);
    assert!(lay.rows.is_empty());
}

#[test]
fn hit_finds_the_icon_the_title_and_each_fact() {
    let lay = layout(&pane(file()), &text(), 12, PANE, &glass_cm());
    let at = |r: Rect| hit(&lay, r.x + 1, r.y + 1);
    assert_eq!(at(lay.icon), Hit::Icon);
    assert_eq!(at(lay.title), Hit::Title);
    assert_eq!(at(lay.rows[1].value), Hit::Row(1));
    assert_eq!(hit(&lay, PANE.right() - 2, PANE.y + 2), Hit::Pane);
    assert_eq!(hit(&lay, PANE.right() + 2, PANE.y + 2), Hit::Nothing);
}

#[test]
fn set_reports_a_change_only_when_the_facts_differ() {
    let mut dp = DetailsPane::default();
    assert!(dp.set(file()));
    assert!(!dp.set(file()));
}

#[test]
fn the_pane_grows_with_the_text() {
    let one = theme_for(Interface::Glass);
    let two = one.with_text_size(200);
    assert_eq!(height(one.text), HEIGHT);
    assert_eq!(height(two.text), 2 * HEIGHT);
}

#[test]
fn access_names_the_pane_and_reads_each_fact() {
    let dp = pane(file());
    let lay = layout(&dp, &text(), 12, PANE, &glass_cm());
    let mut t = Tree::window("Explorer", (700, 100));
    let id = access(&dp, &lay, &mut t, access::ROOT);
    assert_eq!(t.get(id).and_then(|n| n.label()), Some("Details pane"));
    let values: Vec<String> = (t.nodes())
        .filter(|(_, n)| n.role() == Role::Label)
        .filter_map(|(_, n)| n.value().map(str::to_string))
        .collect();
    assert!(values.contains(&"notes.txt".to_string()), "{values:?}");
    assert!(values.contains(&"Size: 4.2 KB".to_string()), "{values:?}");
}

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![("Classic".to_string(), Theme::default())];
    for mode in crate::glass::Mode::ALL {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

/// A stand-in 48 px icon at scale `s`: a blue square inset 8 px.
fn icon(s: i32) -> Canvas {
    let mut c = Canvas::new((ICON * s) as u32, (ICON * s) as u32);
    c.fill_rect(
        Rect::new(8 * s, 8 * s, 32 * s, 32 * s),
        Color::rgb(0x40, 0x80, 0xC0),
    );
    c
}

/// `facts` laid out at 100% and drawn at `theme`'s scale `s`, its icon drawn for that scale.
fn render(theme: &Theme, facts: Facts, s: i32) -> Canvas {
    let one = TextRenderer::load(&theme.fonts);
    let mut dp = pane(facts);
    let lay = layout(&dp, &one, theme.fonts.size_px, PANE, &theme.controls());
    if dp.facts.icon.is_some() {
        dp.facts.icon = Some(icon(s));
    }
    let theme = theme.scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let mut c = Canvas::new((PANE.width * s) as u32, (PANE.height * s) as u32);
    draw(
        &mut c,
        &text,
        &theme.paint(),
        &dp,
        &lay,
        theme.fonts.size_px,
    );
    c
}

fn scenes() -> Vec<(&'static str, Facts)> {
    vec![
        (
            "folder",
            Facts {
                icon: Some(icon(1)),
                title: "Documents".into(),
                subtitle: "11 items".into(),
                rows: vec![("Space free:".into(), "120 GB".into())],
            },
        ),
        (
            "file",
            Facts {
                icon: Some(icon(1)),
                ..file()
            },
        ),
        (
            "several",
            Facts {
                icon: Some(icon(1)),
                title: "3 items selected".into(),
                subtitle: String::new(),
                rows: vec![("Size:".into(), "12.6 KB".into())],
            },
        ),
    ]
}

#[test]
fn details_pane_pins_per_state_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, theme) in looks() {
        for (state, facts) in scenes() {
            for s in [1, 2] {
                let h = crate::pins::fnv(&render(&theme, facts.clone(), s));
                got.push((format!("{name} {state} {s}"), h));
            }
        }
    }
    crate::pins::check("controls/detailspane", &got);
}

/// Glass's backdrop: a pale blue line a design px tall, shading down into the pale face; dark
/// Glass's darker than the light one's throughout.
#[test]
fn the_glass_backdrop_opens_with_a_line_and_shades_into_its_face() {
    let looks = looks();
    for s in [1, 2] {
        let light = render(&looks[1].1, Facts::default(), s);
        let dark = render(&looks[2].1, Facts::default(), s);
        let x = 600 * s;
        let row = |c: &Canvas, y: i32| c.get(x, y) & 0xFF_FFFF;
        assert_eq!(row(&light, 0), 0xCC_D9EA, "scale {s}: the line");
        assert_eq!(
            row(&light, s - 1),
            0xCC_D9EA,
            "scale {s}: the line is a design px"
        );
        assert_eq!(
            row(&light, (HEIGHT - 1) * s),
            0xF1_F5FB,
            "scale {s}: the face"
        );
        let lum = |v: u32| (v >> 16 & 0xFF) + (v >> 8 & 0xFF) + (v & 0xFF);
        assert!(
            lum(row(&light, s)) < lum(row(&light, 3 * s)),
            "scale {s}: shading lighter"
        );
        for y in [0, 2 * s, (HEIGHT - 1) * s] {
            assert!(
                lum(row(&dark, y)) < lum(row(&light, y)),
                "scale {s}: dark at {y}"
            );
        }
    }
}

/// A canvas `w` x `h` design px filled with `fill`, its pixels at scale `s`.
fn picture(w: u32, h: u32, s: i32, fill: Color) -> Canvas {
    let k = s as u32;
    let mut c = Canvas::new(w * k, h * k);
    c.fill_rect(Rect::new(0, 0, (w * k) as i32, (h * k) as i32), fill);
    c.at_scale(s)
}

#[test]
fn a_picture_is_fitted_inside_the_icon_box_and_never_grown() {
    let blue = Color::rgb(0x40, 0x80, 0xC0);
    let u = TextUnits::ONE;
    let big = fit_picture(&picture(94, 60, 2, blue), u);
    assert_eq!((big.width, big.height, big.scale()), (48, 31, 2));
    assert_eq!(big.device_size(), (96, 62));
    let small = picture(20, 12, 2, blue);
    assert_eq!(
        fit_picture(&small, u),
        small,
        "a small picture keeps its size"
    );
    let wide = fit_picture(&picture(94, 60, 1, blue), TextUnits::new(24, 12));
    assert_eq!((wide.width, wide.height), (94, 60), "the box is 96 at 200%");
}

#[test]
fn an_icon_at_the_canvas_scale_is_centred_in_its_box() {
    let theme = theme_for(Interface::Glass);
    let mut dp = pane(Facts::default());
    let lay = layout(&dp, &text(), 12, PANE, &glass_cm());
    let ink = Color::rgb(0xFF, 0x00, 0xFF);
    dp.facts.icon = Some(picture(ICON as u32, ICON as u32, 2, ink));
    let mut c = Canvas::new((PANE.width * 2) as u32, (PANE.height * 2) as u32).at_scale(2);
    draw(&mut c, &text(), &theme.paint(), &dp, &lay, 12);
    let dw = c.device_size().0 as i32;
    let px = |x: i32, y: i32| c.pixels[(y * dw + x) as usize] & 0xFF_FFFF;
    let (x0, y0) = (lay.icon.x * 2, lay.icon.y * 2);
    let (x1, y1) = (lay.icon.right() * 2 - 1, lay.icon.bottom() * 2 - 1);
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        assert_eq!(
            px(x, y),
            0xFF_00FF,
            "the icon fills its box's corner {x},{y}"
        );
    }
    assert_ne!(
        px(x1 + 1, y0),
        0xFF_00FF,
        "nothing past the box's right edge"
    );
}

/// A one-grey 48 px theme picture on dark Glass's backdrop takes window text, at scale 1 and 2.
#[test]
fn a_dark_symbolic_icon_takes_window_text_on_dark_glass() {
    use crate::icon::testing::{dark_glyph, drawn_contrast};
    crate::pins::fonts();
    let theme = looks().swap_remove(2).1;
    let mut got = Vec::new();
    for s in [1, 2] {
        let one = TextRenderer::load(&theme.fonts);
        let scaled = theme.scaled(s);
        let text = TextRenderer::load(&scaled.fonts);
        let drawn = |icon: Canvas| {
            let dp = pane(Facts {
                icon: Some(icon),
                title: "VPN".into(),
                ..Facts::default()
            });
            let lay = layout(&dp, &one, theme.fonts.size_px, PANE, &theme.controls());
            let mut c = Canvas::new((PANE.width * s) as u32, (PANE.height * s) as u32);
            draw(
                &mut c,
                &text,
                &scaled.paint(),
                &dp,
                &lay,
                scaled.fonts.size_px,
            );
            c
        };
        let side = (ICON * s) as u32;
        let before = drawn(Canvas::new(side, side));
        let after = drawn(dark_glyph(side as i32, 1));
        let k = drawn_contrast(&before, &after);
        assert!(k >= 3.0, "@{s}: reads at {k:.2}:1");
        got.push((format!("glass dark {s}"), crate::pins::fnv(&after)));
    }
    crate::pins::check("controls/detailspane_dark_icon", &got);
}

/// A colour icon whose outline vanishes on dark Glass gets the same halo on a scale-2 canvas
/// drawn at paint scale 1 (as Explorer draws the pane) as on a scale-1 canvas at paint scale 2.
#[test]
fn a_haloed_icon_on_a_scale_2_canvas_matches_paint_scale_2() {
    use crate::icon::testing::{dark_knob, haloed_pixels};
    let theme = looks().swap_remove(2).1;
    let knob = dark_knob();
    let px: Vec<u32> = (0..32 * 32)
        .map(|i| knob.get(i % 32 / 2, i / 32 / 2))
        .collect();
    let knob = Canvas::from_pixels(32, 32, px);
    let haloed = |cs: i32, ps: i32, icon: Canvas| {
        let paint = theme.scaled(ps);
        let one = TextRenderer::load(&theme.fonts);
        let text = TextRenderer::load(&paint.fonts);
        let lay = layout(&pane(file()), &one, 12, PANE, &glass_cm());
        let drawn = |icon: Option<Canvas>| {
            let k = (cs * ps) as u32;
            let mut c = Canvas::new(PANE.width as u32 * k, PANE.height as u32 * k).at_scale(cs);
            let dp = pane(Facts { icon, ..file() });
            draw(
                &mut c,
                &text,
                &paint.paint(),
                &dp,
                &lay,
                paint.fonts.size_px,
            );
            c
        };
        haloed_pixels(&drawn(None), &drawn(Some(icon)))
    };
    let paint_2 = haloed(1, 2, knob.clone());
    assert!(paint_2 > 0, "the knob is haloed");
    assert_eq!(haloed(2, 1, knob.at_scale(2)), paint_2);
}
