use crate::blue::{Tone, Variant};
use crate::controls::menu::{
    MenuItem, MenuLayout, MenuStyle, draw_menu_at, draw_menu_shadow, place_submenu_beside,
};
use crate::interface::Interface;
use crate::interfaces::{blue_start_menus, theme_for};
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::{Color, FontConfig, Theme};

const AT: (i32, i32) = (10, 10);
const W: i32 = 320;
const H: i32 = 150;

#[derive(Clone, Copy, Debug)]
enum Lit {
    Rest,
    Row,
    FolderOpen,
    Greyed,
}

const STATES: [Lit; 4] = [Lit::Rest, Lit::Row, Lit::FolderOpen, Lit::Greyed];

/// Their labels are blank so the pixels hold no text.
fn rows() -> Vec<MenuItem> {
    vec![
        MenuItem::entry("").submenu(true),
        MenuItem::entry("").submenu(true),
        MenuItem::entry(""),
        MenuItem::entry("").enabled(false),
    ]
}

fn laid_out(theme: &Theme, text: &TextRenderer, items: &[MenuItem]) -> MenuLayout {
    let style = MenuStyle::context_for(theme, items).fit(text, items, theme.fonts.size_px, W);
    MenuLayout::compute_styled(&style, items, usize::MAX)
}

/// One menu with its shadow at `at` (design px), as the compositor draws a level.
fn draw_level(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    at: (i32, i32),
    layout: &MenuLayout,
    items: &[MenuItem],
    hovered: Option<usize>,
) {
    let d = theme.scale;
    let l = layout.scaled(d);
    let shadow = draw_menu_shadow(theme, l.width, l.height, l.height + 5 * d);
    c.blit_over(at.0 * d, at.1 * d, &shadow);
    draw_menu_at(c, (at.0 * d, at.1 * d), theme, text, &l, items, hovered, "", false);
}

/// The Start menu's menu in `v` at `d` over white, at `lit`; with its layout.
fn scene(v: impl Into<Tone>, d: i32, lit: Lit) -> (Canvas, MenuLayout) {
    let v = v.into();
    let base = theme_for(Interface::Classic);
    let one = blue_start_menus(&base, v);
    let theme = blue_start_menus(&base.scaled(d), v);
    let text = TextRenderer::load(&FontConfig::default());
    let items = rows();
    let layout = laid_out(&one, &text, &items);
    let mut c = Canvas::new((W * d) as u32, (H * d) as u32);
    c.fill_rect(c.bounds(), Color::rgb(0xFF, 0xFF, 0xFF));
    let hovered = match lit {
        Lit::Rest => None,
        Lit::Row => Some(2),
        Lit::FolderOpen => Some(0),
        Lit::Greyed => Some(3),
    };
    draw_level(&mut c, &theme, &text, AT, &layout, &items, hovered);
    if let Lit::FolderOpen = lit {
        let child_items = vec![MenuItem::entry(""), MenuItem::entry("")];
        let child = laid_out(&one, &text, &child_items);
        let parent = Rect::new(AT.0, AT.1, layout.width, layout.height);
        let row = layout.rows[0];
        let row = Rect::new(AT.0 + row.x, AT.1 + row.y, row.width, row.height);
        let at = place_submenu_beside(
            parent,
            row,
            (child.width, child.height),
            Rect::new(0, 0, W, H),
            child.style.inset,
        );
        draw_level(&mut c, &theme, &text, at, &child, &child_items, None);
    }
    (c, layout)
}

use crate::pins::fnv;

#[test]
fn the_start_menus_pin_per_state_in_two_schemes_and_every_twin_at_scale_1_and_2() {
    let got: Vec<_> = [Variant::Blue.into(), Variant::Olive.into()]
        .into_iter()
        .chain(Variant::ALL.map(|v| Tone::new(v, true)))
        .flat_map(|v| [1, 2].map(move |d| (v, d)))
        .flat_map(|(v, d)| {
            STATES.map(|lit| (format!("{v:?} {d} {lit:?}"), fnv(&scene(v, d, lit).0)))
        })
        .collect();
    crate::pins::check("blue/start_menus", &got);
}
