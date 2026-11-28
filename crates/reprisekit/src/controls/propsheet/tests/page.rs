use super::*;
use crate::glass;
use crate::interface::Interface;
use crate::interfaces::theme_with;
use crate::look::widgets::page;

fn glass_themes() -> [(&'static str, Theme); 2] {
    [glass::Mode::Light, glass::Mode::Dark].map(|mode| {
        let g = glass::Settings {
            mode,
            ..glass::Settings::default()
        };
        let name = match mode {
            glass::Mode::Light => "light",
            glass::Mode::Dark => "dark",
        };
        (
            name,
            theme_with(Interface::Glass, Default::default(), false, &g),
        )
    })
}

const GROUP: Rect = Rect::new(20, 48, 358, 80);

/// A list sheet whose pages hold a group box over a check box, then a link.
fn section_sheet() -> PropSheet {
    let page = || {
        Form::new(vec![
            Item::group("group", GROUP, "Plans"),
            Item::check("check", 32, 68, "Balanced"),
            Item::link_at("link", 32, 150, 160, "Change plan settings"),
        ])
    };
    PropSheet::with_list(LINK_GROUPS, vec![page(), page(), page()], (398, 424))
}

fn draw_at(s: &PropSheet, theme: &Theme, scale: i32) -> Canvas {
    let theme = theme.scaled(scale);
    let text = TextRenderer::load(&theme.fonts);
    let mut c = Canvas::new((s.size.0 * scale) as u32, (s.size.1 * scale) as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    draw(&mut c, &text, &theme.paint(), s, false, theme.fonts.size_px);
    c
}

/// Under Glass a list sheet is a settings page: the pane's ground under the list and past it,
/// down to the band; the open page's name in the heading ink; no frame round the page; a group
/// box drawn as its label over a rule.
#[test]
fn a_glass_list_sheet_is_a_settings_page() {
    let mut got = Vec::new();
    for (name, theme) in glass_themes() {
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let inks = page::inks(&theme.paint()).expect("Glass has page inks");
        let s = section_sheet();
        let l = s.layout(&text, px);
        let frame = l.list.as_ref().unwrap().frame;
        for k in [1, 2] {
            let c = draw_at(&s, &theme, k);
            got.push((format!("{name} {k}"), crate::pins::hash(&c)));
            let at = |x: i32, y: i32| c.get(x * k, y * k);
            let cs = &theme.colors;
            let y = frame.bottom() - 4;
            for x in [0, frame.x + 2, frame.right() + 1] {
                let v = at(x, y);
                assert!(
                    v != cs.window.argb() && v != cs.button_face.argb(),
                    "{name} x{k}: the pane at ({x}, {y})"
                );
            }
            assert_eq!(at(0, 2), at(frame.right() + 1, 2), "{name} x{k}: one row");
            assert_eq!(
                at(l.page.x, y),
                cs.window.argb(),
                "{name} x{k}: no page frame"
            );
            let t = l.title.scaled(k);
            let heading = (t.y..t.bottom())
                .any(|y| (t.x..t.x + 80 * k).any(|x| c.get(x, y) == inks.heading.argb()));
            assert!(heading, "{name} x{k}: the heading ink");
            let g = Rect::new(
                GROUP.x + s.list_advance(),
                GROUP.y,
                GROUP.width,
                GROUP.height,
            );
            let rule = (g.y - 8..g.y + 4).any(|y| at(g.right() - 2, y) == inks.rule.argb());
            assert!(rule, "{name} x{k}: the section's rule");
            for (x, y) in [(g.x, g.bottom() - 1), (g.right() - 1, g.y + 30)] {
                assert_eq!(
                    at(x, y),
                    cs.window.argb(),
                    "{name} x{k}: no box at ({x}, {y})"
                );
            }
        }
    }
    crate::pins::check("controls/settings_page", &got);
}

/// The pointer on a pane row or a page link lights it: the hot ink, underlined; off them both
/// go back to their own ink without a line.
#[test]
fn the_pointer_underlines_a_pane_row_and_a_page_link() {
    let mut got = Vec::new();
    for (name, theme) in glass_themes() {
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let inks = page::inks(&theme.paint()).unwrap();
        let mut s = section_sheet();
        let rows = s.layout(&text, px).list.unwrap().rows;
        let link = s.open().item("link").unwrap().rect;
        let hot_row = (rows[2].x + 20, rows[2].y + 5);
        let hot_link = (link.x + 4, link.y + 5);
        for (state, spot) in [
            ("idle", None),
            ("row", Some(hot_row)),
            ("link", Some(hot_link)),
        ] {
            match spot {
                Some((x, y)) => {
                    let hit = s.hit(x, y, &text, px);
                    assert_eq!(s.motion(x, y, hit), Event::Redraw, "{name} {state}");
                }
                None => {
                    s.leave();
                }
            }
            for k in [1, 2] {
                let c = draw_at(&s, &theme, k);
                got.push((format!("{name} {state} {k}"), crate::pins::hash(&c)));
                let lit = |r: Rect| {
                    let r = r.scaled(k);
                    (r.y..r.bottom())
                        .any(|y| (r.x..r.right()).any(|x| c.get(x, y) == inks.link_hot.argb()))
                };
                assert_eq!(lit(rows[2]), state == "row", "{name} {state} x{k}: the row");
                assert_eq!(lit(link), state == "link", "{name} {state} x{k}: the link");
            }
        }
        s.leave();
        assert_eq!(
            s.list_mut().unwrap().hot,
            None,
            "{name}: leaving clears the row"
        );
    }
    crate::pins::check("controls/settings_page_hot", &got);
}
