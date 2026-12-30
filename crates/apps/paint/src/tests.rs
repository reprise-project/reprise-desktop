use super::*;
use crate::bitmap::{BLACK, TRANSPARENT};
use crate::dialogs::{Fx, Kind};
use crate::history::History;
use crate::mapping::Zoom;
use crate::view::Lay;
use repriseapp::filedlg::Driven;
use repriseapp::picture::Effect;
use repriseapp::{
    BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Frame, FrameCheck, KeyInput, Mods, PointerInput,
};
use reprisebus::testbus::until;
use reprisebus::testsession::TestDir as _;
use reprisefs::icc::Embedded;
use reprisefs::stillfile::{PngLevel, Still};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::ribbon::{self, Piece, Target};
use reprisekit::controls::toolbox::{self, Hit};
use reprisekit::controls::{palette, statusbar};
use reprisekit::interface::Interface;
use reprisekit::pins::fnv;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::keysym;
use reprisekit::theme::Theme;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

const PNG: Still = Still::Png(PngLevel::Default);

pub(crate) fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        Rc::new(TextRenderer::load(&Theme::default().fonts)),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size(view::INITIAL_SIZE)
}

pub(crate) fn fresh() -> (Paint, Ctx) {
    (Paint::new(None), test_ctx())
}

pub(crate) fn press(x: i32, y: i32, button: u32) -> Event {
    Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods: Mods::default() })
}

pub(crate) fn release(x: i32, y: i32, button: u32) -> Event {
    Event::Pointer(PointerInput::Release { x, y, button, mods: Mods::default() })
}

/// The main window's close box, which the host keeps from Paint under a modal child.
pub(crate) fn press_close(p: &mut Paint, ctx: &mut Ctx) -> Reply {
    assert!(close_reaches(p, ctx), "a modal child covers the main window");
    p.event(MAIN, Event::CloseRequest, ctx)
}

pub(crate) fn close_reaches(p: &Paint, ctx: &Ctx) -> bool {
    repriseapp::reaches(p, MAIN, &Event::CloseRequest, ctx)
}

fn alt(ch: char) -> Event {
    Event::Key(KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: Mods::ALT,
        edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
    })
}

fn motion(x: i32, y: i32) -> Event {
    Event::Pointer(PointerInput::Motion { x, y })
}

pub(crate) fn key(sym: u32, ctrl: bool) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: Mods { ctrl, ..Mods::default() }, edit: None })
}

fn ctrl_shift(sym: u32) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: Mods { shift: true, ..Mods::CTRL }, edit: None })
}

/// The window point over picture pixel `(x, y)`'s middle.
fn at(p: &Paint, l: &Lay, x: i32, y: i32) -> (i32, i32) {
    let r = p.on_window(l, Rect::new(x, y, 1, 1));
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn drag(p: &mut Paint, ctx: &mut Ctx, from: (i32, i32), to: (i32, i32), button: u32) -> Reply {
    let l = p.lay(ctx);
    let (a, b) = (at(p, &l, from.0, from.1), at(p, &l, to.0, to.1));
    p.event(MAIN, press(a.0, a.1, button), ctx);
    p.event(MAIN, motion(b.0, b.1), ctx);
    p.event(MAIN, release(b.0, b.1, button), ctx)
}

fn set_edit(f: &mut Form, id: &str, s: &str) {
    if let Some(edit) = f.edit_mut(id) {
        *edit = reprisekit::textedit::TextEdit::new(s, false);
    }
}

fn tool_point(p: &Paint, ctx: &Ctx, tool: Tool) -> (i32, i32) {
    let l = p.lay(ctx);
    let tb = p.toolbox(None, ctx);
    let i = doc::TOOLS.iter().position(|&t| t == tool).unwrap();
    let r = toolbox::layout(&tb, l.tools).tools[i];
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn pick(p: &mut Paint, ctx: &mut Ctx, tool: Tool) {
    if p.lay(ctx).ribbon.is_some() {
        click_command(p, ctx, &view::tool_name(tool), Piece::Main);
        assert_eq!(p.tool, tool);
        return;
    }
    let (x, y) = tool_point(p, ctx, tool);
    p.event(MAIN, press(x, y, BTN_LEFT), ctx);
    p.event(MAIN, release(x, y, BTN_LEFT), ctx);
    assert_eq!(p.tool, tool);
}

fn glass_ctx(size: (i32, i32)) -> Ctx {
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Glass);
    ctx.text = Rc::new(TextRenderer::load(&ctx.theme.fonts));
    ctx.size = size;
    ctx
}

fn ribbon_layout(p: &Paint, ctx: &Ctx) -> ribbon::Layout {
    p.ribbon_layout(p.lay(ctx).ribbon.expect("the ribbon shows"), ctx)
}

fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn click(p: &mut Paint, ctx: &mut Ctx, (x, y): (i32, i32), button: u32) -> Reply {
    p.event(MAIN, press(x, y, button), ctx);
    p.event(MAIN, release(x, y, button), ctx)
}

/// Opens the command's group first when it is folded.
fn command_target(p: &mut Paint, ctx: &mut Ctx, label: &str, piece: Piece) -> Target {
    p.sync_ribbon(ctx, Some(1));
    let tab = &p.ribbon.tabs[p.ribbon.current];
    let (group, command) = (tab.groups.iter().enumerate())
        .find_map(|(g, gr)| {
            let i = gr.commands.iter().position(|c| c.label == label)?;
            Some((g, i))
        })
        .unwrap_or_else(|| panic!("no {label:?} on the current tab"));
    let l = ribbon_layout(p, ctx);
    if p.ribbon.drawer.is_none() {
        match l.panel {
            None => {
                click(p, ctx, centre(l.tabs[p.ribbon.current]), BTN_LEFT);
            }
            Some(_) if l.groups[group].folded => {
                click(p, ctx, centre(l.groups[group].bounds), BTN_LEFT);
            }
            Some(_) => {}
        }
    }
    Target::Command { group, command, piece }
}

fn click_command(p: &mut Paint, ctx: &mut Ctx, label: &str, piece: Piece) -> Reply {
    let t = command_target(p, ctx, label, piece);
    let r = p.ribbon.target_rect(&ribbon_layout(p, ctx), t).unwrap();
    click(p, ctx, centre(r), BTN_LEFT)
}

#[test]
fn a_press_on_the_tool_box_picks_the_tool_and_its_option() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Line);
    let l = p.lay(&ctx);
    let tb = p.toolbox(None, &ctx);
    let lay = toolbox::layout(&tb, l.tools);
    let r = lay.options[3];
    assert_eq!(toolbox::hit(&lay, r.x + 1, r.y + 1), Some(Hit::Option(3)));
    p.event(MAIN, press(r.x + 1, r.y + 1, BTN_LEFT), &mut ctx);
    assert_eq!(p.doc.opts.width, view::WIDTHS[3]);
    assert_eq!(p.toolbox(None, &ctx).option, Some(3));
}

#[test]
fn swatches_set_the_first_color_on_the_left_and_the_second_on_the_right() {
    let (mut p, mut ctx) = fresh();
    let l = p.lay(&ctx);
    let pal = p.palette(&ctx);
    let lay = palette::layout(&pal, l.colors);
    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    let blue = art::PALETTE.iter().position(|(_, n)| n() == "Blue").unwrap();
    let (r, b) = (lay.swatches[red], lay.swatches[blue]);
    p.event(MAIN, press(r.x + 4, r.y + 4, BTN_LEFT), &mut ctx);
    p.event(MAIN, press(b.x + 4, b.y + 4, BTN_RIGHT), &mut ctx);
    assert_eq!(p.doc.primary, 0xFFFF_0000);
    assert_eq!(p.doc.secondary, 0xFF00_00FF);
}

fn shift_key(sym: u32) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: Mods::SHIFT, edit: None })
}

/// The focused node of the main window's access tree.
fn focused_name(p: &mut Paint, ctx: &Ctx) -> Option<String> {
    let mut tree = reprisekit::access::Tree::new(reprisekit::access::node(
        reprisekit::access::accesskit::Role::Window,
        Rect::new(0, 0, ctx.size.0, ctx.size.1),
    ));
    p.access(MAIN, &mut tree, ctx);
    let n = tree.get(tree.focus())?;
    tree.name_of(n)
}

#[test]
fn the_keyboard_picks_a_tool_and_both_colours_in_the_tool_and_colour_boxes() {
    let (mut p, mut ctx) = fresh();
    let swatch = |name: &str| art::PALETTE.iter().find(|(_, n)| n() == name).unwrap().0.argb();
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Pencil"));
    p.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    assert_eq!(p.tool, Tool::Pencil, "an arrow only moves the focus");
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Brush"));
    p.event(MAIN, key(keysym::SPACE, false), &mut ctx);
    assert_eq!(p.tool, Tool::Brush);

    let tip = |p: &Paint| (p.doc.opts.brush.tip, p.doc.opts.brush.size);
    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Round, 4 pixels"));
    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    assert_eq!(tip(&p), view::TIPS[4], "the tip under it, at once");
    p.event(MAIN, key(keysym::LEFT, false), &mut ctx);
    assert_eq!(tip(&p), view::TIPS[3]);
    p.event(MAIN, shift_key(keysym::ISO_LEFT_TAB), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Brush"));

    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    p.event(MAIN, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(p.tool, Tool::Curve, "two rows down from Brush");

    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Black"));
    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    p.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    p.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Red"));
    p.event(MAIN, key(keysym::SPACE, false), &mut ctx);
    assert_eq!(p.doc.primary, swatch("Red"));
    p.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    p.event(MAIN, shift_key(keysym::SPACE), &mut ctx);
    assert_eq!(p.doc.secondary, swatch("Yellow"));
    p.event(MAIN, key(keysym::UP, false), &mut ctx);
    p.event(MAIN, key(keysym::RETURN, true), &mut ctx);
    assert_eq!(p.doc.secondary, swatch("Olive"), "Ctrl+Enter sets the secondary");
    p.event(MAIN, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(p.doc.primary, swatch("Olive"));
    assert_eq!(p.tool, Tool::Curve, "the colour box leaves the tool alone");

    p.event(MAIN, shift_key(keysym::ISO_LEFT_TAB), &mut ctx);
    p.event(MAIN, shift_key(keysym::ISO_LEFT_TAB), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Curve"));
}

#[test]
fn enter_in_the_colour_box_closes_a_polygon_in_progress_and_leaves_the_colour() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Polygon);
    drag(&mut p, &mut ctx, (1, 1), (8, 1), BTN_LEFT);
    assert!(p.doc.pending());
    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    let primary = p.doc.primary;
    p.event(MAIN, key(keysym::RETURN, false), &mut ctx);
    assert!(!p.doc.pending());
    assert_eq!(p.doc.primary, primary);
}

#[test]
fn a_click_on_a_swatch_or_a_tool_takes_the_keyboard_there() {
    let (mut p, mut ctx) = fresh();
    let l = p.lay(&ctx);
    let lay = palette::layout(&p.palette(&ctx), l.colors);
    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    let r = lay.swatches[red];
    p.event(MAIN, press(r.x + 4, r.y + 4, BTN_LEFT), &mut ctx);
    p.event(MAIN, release(r.x + 4, r.y + 4, BTN_LEFT), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Red"));
    p.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Yellow"));
    pick(&mut p, &mut ctx, Tool::Brush);
    assert_eq!(focused_name(&mut p, &ctx).as_deref(), Some("Brush"));
}

#[test]
fn a_motion_keeps_the_tool_pictures_drawn_and_lights_a_tool_only_over_the_tool_box() {
    let (mut p, mut ctx) = fresh();
    let (w, h) = ctx.size;
    p.draw(MAIN, &mut Canvas::with_scale(w as u32, h as u32, 2), &ctx);
    let l = p.lay(&ctx);
    let brush = tool_point(&p, &ctx, Tool::Brush);
    for (x, y) in [at(&p, &l, 5, 5), brush] {
        p.event(MAIN, motion(x, y), &mut ctx);
    }
    assert_eq!(p.tool_hot, Some(Tool::Brush as usize));
    let kept = p.glyphs.0.borrow().as_ref().map(|(s, _)| *s);
    assert_eq!(kept, Some(2), "the next frame at scale 2 draws no tool again");

    let mut ctx = glass_ctx(view::INITIAL_SIZE);
    let mut p = Paint::new(None);
    p.event(MAIN, Event::Focus(true), &mut ctx);
    let view = p.lay(&ctx).view;
    p.event(MAIN, motion(view.x + 5, view.y + 10), &mut ctx);
    assert_eq!(p.tool_hot, None, "a look with the ribbon has no tool box");
}

#[test]
fn a_key_draws_the_focus_mark_in_the_box_the_keyboard_is_in() {
    let (mut p, mut ctx) = fresh();
    let draw = |p: &mut Paint, ctx: &Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        p.draw(MAIN, &mut c, ctx);
        c
    };
    let l = p.lay(&ctx);
    let tools = toolbox::layout(&p.toolbox(None, &ctx), l.tools);
    let wells = palette::layout(&p.palette(&ctx), l.colors);
    let cells = |c: &Canvas, r: Rect| -> Vec<u32> {
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect()
    };
    let pencil = tools.tools[p.tool_focus];
    let before = draw(&mut p, &ctx);
    p.event(MAIN, key(keysym::SHIFT_L, false), &mut ctx);
    let keyed = draw(&mut p, &ctx);
    assert_ne!(cells(&before, pencil), cells(&keyed, pencil), "the mark on Pencil");
    p.event(MAIN, key(keysym::TAB, false), &mut ctx);
    let tabbed = draw(&mut p, &ctx);
    assert_eq!(cells(&tabbed, pencil), cells(&before, pencil));
    let black = wells.swatches[0];
    assert_ne!(cells(&tabbed, black), cells(&before, black), "the mark on Black");
}

#[test]
fn at_100_percent_a_picture_px_is_one_device_px_at_every_scale() {
    for d in SCALES {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(480, 320, WHITE);
        at_output(&mut p, d, &mut ctx);
        for zoom in [1, 2, 4] {
            p.zoom = Zoom::times(zoom);
            let l = p.lay(&ctx);
            let r = l.map.device_rect(p.doc.img.bounds());
            assert_eq!((r.width, r.height), (480 * zoom, 320 * zoom), "@{d} x{zoom}");
            let (bar, _) = p.status(&l, &ctx).unwrap();
            let shown = bar.panels.last().unwrap().text.clone();
            assert_eq!(shown, format!("{}%", 100 * zoom), "@{d} x{zoom}");
        }
    }
}

#[test]
fn a_drag_on_the_picture_draws_at_every_zoom() {
    for zoom in [1, 4] {
        let (mut p, mut ctx) = fresh();
        p.zoom = Zoom::times(zoom);
        pick(&mut p, &mut ctx, Tool::Line);
        drag(&mut p, &mut ctx, (2, 3), (9, 3), BTN_LEFT);
        for x in 2..=9 {
            assert_eq!(p.doc.img.get(x, 3), Some(BLACK), "zoom {zoom}, x {x}");
        }
        assert_eq!(p.doc.img.get(10, 3), Some(WHITE));
        assert!(p.doc.dirty && p.doc.hist.can_undo());
        p.event(MAIN, key(0x7a, true), &mut ctx);
        assert_eq!(p.doc.img.get(5, 3), Some(WHITE), "Ctrl+Z takes it back");
    }
}

#[test]
fn the_picker_sets_a_color_and_goes_back_to_the_tool_before() {
    let (mut p, mut ctx) = fresh();
    p.doc.img.set(4, 4, 0xFF12_3456);
    pick(&mut p, &mut ctx, Tool::Brush);
    pick(&mut p, &mut ctx, Tool::Picker);
    drag(&mut p, &mut ctx, (4, 4), (4, 4), BTN_RIGHT);
    assert_eq!(p.doc.secondary, 0xFF12_3456);
    assert_eq!(p.tool, Tool::Brush);
}

#[test]
fn the_text_toolbar_is_up_only_with_the_text_tool() {
    let (mut p, mut ctx) = fresh();
    let toolbar_row = |p: &mut Paint| {
        p.sync_menus();
        matches!(
            p.bar.menus[menu::title::VIEW][menu::row::TEXT_TOOLBAR],
            reprisekit::controls::menu::MenuItem::Entry { enabled: true, .. }
        )
    };
    assert!(!toolbar_row(&mut p), "View > Text Toolbar greys without the text tool");
    pick(&mut p, &mut ctx, Tool::Text);
    assert!(p.fonts.is_some() && toolbar_row(&mut p));
    pick(&mut p, &mut ctx, Tool::Picker);
    assert!(p.fonts.is_none());
    drag(&mut p, &mut ctx, (4, 4), (4, 4), BTN_LEFT);
    assert_eq!(p.tool, Tool::Text);
    assert!(p.fonts.is_some(), "and going back to the text tool opens it again");
    pick(&mut p, &mut ctx, Tool::Select);
    assert!(p.fonts.is_none());
    assert!(!toolbar_row(&mut p));
    pick(&mut p, &mut ctx, Tool::Text);
    p.event(FONTS, Event::CloseRequest, &mut ctx);
    pick(&mut p, &mut ctx, Tool::Picker);
    drag(&mut p, &mut ctx, (4, 4), (4, 4), BTN_LEFT);
    assert!(p.fonts.is_none(), "closed by hand, it stays closed");
    p.command(menu::title::VIEW, menu::row::TEXT_TOOLBAR, &ctx);
    assert!(p.fonts.is_some());
}

#[test]
fn the_picture_starts_below_a_fonts_bar_lying_across_the_top_of_the_canvas() {
    let (mut p, mut ctx) = fresh();
    let before = p.lay(&ctx).view;
    pick(&mut p, &mut ctx, Tool::Text);
    let bar = Rect::new(before.right() - 300, before.y - 10, 300, 60);
    ctx.tool_frames = vec![(FONTS, bar)];
    let l = p.lay(&ctx);
    assert_eq!((l.view.y, l.view.bottom()), (bar.bottom(), before.bottom()));
    assert!(!p.on_window(&l, p.doc.img.bounds()).intersects(bar));
    let moved = Rect::new(before.x + 100, before.y + 100, 300, 60);
    ctx.tool_frames = vec![(FONTS, moved)];
    assert_eq!(p.lay(&ctx).view, before, "a bar moved onto the canvas leaves it in place");
    ctx.tool_frames = vec![(FONTS, bar)];
    pick(&mut p, &mut ctx, Tool::Pencil);
    assert_eq!(p.lay(&ctx).view, before, "a closed bar leaves it in place");
}

#[test]
fn the_magnifier_zooms_in_on_the_point_and_back_out() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Magnifier);
    drag(&mut p, &mut ctx, (300, 200), (300, 200), BTN_LEFT);
    assert_eq!(p.zoom, Zoom::times(4));
    let l = p.lay(&ctx);
    let mid = (l.view.x + l.view.width / 2, l.view.y + l.view.height / 2);
    let (x, y) = p.to_picture(&l, mid.0, mid.1);
    assert!((x - 300).abs() <= 1 && (y - 200).abs() <= 1, "{x},{y} is in the middle");
    drag(&mut p, &mut ctx, (300, 200), (300, 200), BTN_LEFT);
    assert_eq!(p.zoom, Zoom::times(1));
}

#[test]
fn a_zoom_picked_in_the_magnifiers_box_applies_at_once_about_the_middle() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Magnifier);
    drag(&mut p, &mut ctx, (300, 200), (300, 200), BTN_LEFT);
    assert_eq!(p.zoom, Zoom::times(4));
    let middle = |p: &Paint, ctx: &Ctx| {
        let l = p.lay(ctx);
        p.to_picture(&l, l.view.x + l.view.width / 2, l.view.y + l.view.height / 2)
    };
    let option = |p: &mut Paint, ctx: &mut Ctx, i: usize| {
        let lay = toolbox::layout(&p.toolbox(None, ctx), p.lay(ctx).tools);
        let r = lay.options[i];
        p.event(MAIN, press(r.x + 1, r.y + 1, BTN_LEFT), ctx);
    };
    option(&mut p, &mut ctx, 1);
    assert_eq!((p.zoom, p.toolbox(None, &ctx).option), (Zoom::times(2), Some(1)));
    let (x, y) = middle(&p, &ctx);
    assert!((x - 300).abs() <= 1 && (y - 200).abs() <= 1, "{x},{y} stays in the middle");
    option(&mut p, &mut ctx, 0);
    assert_eq!(p.zoom, Zoom::times(1));
}

#[test]
fn the_grid_shows_from_four_times() {
    let (mut p, ctx) = fresh();
    p.doc.img = Bitmap::new(20, 20, BLACK);
    for (zoom, grid) in [(2, false), (4, true)] {
        p.zoom = Zoom::times(zoom);
        let l = p.lay(&ctx);
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        p.draw(MAIN, &mut c, &ctx);
        let (x, y) = (l.origin.0, l.origin.1 + 1);
        let line = c.get(x, y) & 0xFF_FFFF == 0x80_8080;
        assert_eq!(line, grid, "zoom {zoom}");
        assert_eq!(c.get(x + 1, y + 1) & 0xFF_FFFF, 0, "inside a pixel at zoom {zoom}");
    }
}

#[test]
fn copy_puts_the_selection_on_the_clipboard_as_png_and_paste_floats_it() {
    let (mut p, mut ctx) = fresh();
    p.doc.img.fill_rect(Rect::new(2, 2, 3, 2), BLACK);
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (2, 2), (4, 3), BTN_LEFT);
    let reply = p.event(MAIN, key(0x63, true), &mut ctx);
    let png = reply.copy_image.expect("Ctrl+C copies the selection");
    let copied = file::decode(&png).unwrap();
    assert_eq!((copied.w, copied.h), (3, 2));
    assert!(copied.px.iter().all(|&c| c == BLACK));
    repriseapp::fake_clipboard(|c| c.image = true);
    p.sync_menus();
    let reply = p.event(MAIN, key(0x76, true), &mut ctx);
    assert!(reply.paste_image, "Ctrl+V asks for the clipboard's picture");
    p.event(MAIN, Event::PastedImage(png.to_vec()), &mut ctx);
    let s = p.doc.sel.as_ref().expect("the paste is a selection");
    assert!(s.float.is_some());
    assert_eq!(s.rect, Rect::new(0, 0, 3, 2));
    p.event(MAIN, key(0xff0d, false), &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(BLACK), "Enter lays it down");
    repriseapp::fake_clipboard(|c| c.image = false);
}

#[test]
fn ctrl_shift_v_asks_for_the_clipboard_s_picture_as_ctrl_v_does() {
    let (mut p, mut ctx) = fresh();
    repriseapp::fake_clipboard(|c| c.image = true);
    p.sync_menus();
    let reply = p.event(MAIN, ctrl_shift(0x56), &mut ctx);
    repriseapp::fake_clipboard(|c| c.image = false);
    assert!(reply.paste_image);
}

#[test]
fn paste_floats_a_copied_picture_file_when_the_clipboard_holds_no_picture() {
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("copied.png");
    file::save(&Bitmap::new(2, 3, BLACK), &copied, &PNG).unwrap();
    let (mut p, mut ctx) = fresh();
    repriseapp::fake_clipboard(|c| c.files = true);
    p.sync_menus();
    let paste = &p.bar.menus[menu::title::EDIT][menu::row::PASTE];
    let live = matches!(paste, MenuItem::Entry { enabled: true, .. });
    let reply = p.event(MAIN, key(0x76, true), &mut ctx);
    repriseapp::fake_clipboard(|c| c.files = false);
    assert!(live);
    assert!(reply.paste_files && !reply.paste_image);
    let clip = reprisefs::fileclip::FileClip { paths: vec![copied], cut: false };
    p.event(MAIN, Event::PastedFiles(clip, None), &mut ctx);
    let s = p.doc.sel.as_ref().expect("the file's picture floats");
    assert_eq!(s.rect, Rect::new(0, 0, 2, 3));
    assert!(s.float.as_ref().is_some_and(|f| f.px.iter().all(|&c| c == BLACK)));
}

#[test]
fn a_floating_paste_a_polygon_or_typed_text_holds_off_a_log_off() {
    let (mut p, mut ctx) = fresh();
    let png = file::encode(&Bitmap::new(2, 2, BLACK), &PNG, None).unwrap().bytes;
    p.event(MAIN, Event::PastedImage(png), &mut ctx);
    assert!(!p.doc.dirty);
    assert!(p.unsaved.lock().unwrap().is_some());

    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Polygon);
    drag(&mut p, &mut ctx, (1, 1), (8, 1), BTN_LEFT);
    assert!(p.doc.pending() && !p.doc.dirty);
    assert!(p.unsaved.lock().unwrap().is_some(), "an open polygon holds");

    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
    p.event(MAIN, letter('H'), &mut ctx);
    assert!(!p.doc.dirty);
    assert!(p.unsaved.lock().unwrap().is_some());
}

#[test]
fn an_empty_paste_changes_nothing() {
    let (mut p, mut ctx) = fresh();
    p.event(MAIN, Event::PastedImage(Vec::new()), &mut ctx);
    assert!(p.doc.sel.is_none() && p.prompt.is_empty());
}

const JXL: &[u8] = &[0xff, 0x0a, 0, 0];
const AVIF: &[u8] = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf\0\0\x01\x0ameta";

/// reprise-decode's answer: black, then transparent.
const SENDS_2X1: &str =
    r"printf '\000\002\000\000\000\001\000\000\000\000\000\000\377\000\000\000\000'";

/// Decodes JPEG XL and AVIF with a stand-in that runs `body` after reading its request.
fn with_fake_helper(dir: &Path, body: &str) -> Paint {
    use repriseapp::decode::{Format, HelperDecoder};
    // A 1-byte core limit skips the core dump handler; a limit of 0 still runs it.
    let body = format!("prlimit --core=1 --pid $$\ncat >/dev/null\n{body}");
    let path = reprisebus::testbus::script(dir, "reprise-decode", &body);
    let mut p = Paint::new(None);
    p.decoders = Decoders::built_in();
    for format in [Format::Jxl, Format::Avif] {
        (p.decoders).register(Box::new(HelperDecoder::at(format, path.clone())));
    }
    p.confined = Arc::new(Decoders::confined(|format| HelperDecoder::at(format, path.clone())));
    p
}

pub(crate) fn prompt_text(p: &Paint) -> Option<String> {
    p.prompt.up().map(|(b, _)| b.fields.text.clone())
}

#[test]
fn a_pasted_jpeg_xl_or_avif_is_decoded_by_reprise_decode_and_floats() {
    let dir = tempfile::tempdir().unwrap();
    for bytes in [JXL, AVIF] {
        let mut ctx = test_ctx();
        let mut p = with_fake_helper(dir.path(), SENDS_2X1);
        p.event(MAIN, Event::PastedImage(bytes.to_vec()), &mut ctx);
        assert!(p.prompt.is_empty(), "{:?}", prompt_text(&p));
        let s = p.doc.sel.as_ref().expect("the paste is a selection");
        assert!(s.float.is_some());
        assert_eq!(s.rect, Rect::new(0, 0, 2, 1));
    }
}

#[test]
fn a_pasted_picture_reprise_decode_cannot_read_says_what_an_unreadable_png_does() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.event(MAIN, Event::PastedImage(b"\x89PNG\r\n\x1a\ncut".to_vec()), &mut ctx);
    let png = prompt_text(&p).expect("an unreadable PNG is refused");
    for body in ["exit 0", "kill -ABRT $$"] {
        for bytes in [JXL, AVIF] {
            let mut p = with_fake_helper(dir.path(), body);
            p.event(MAIN, Event::PastedImage(bytes.to_vec()), &mut ctx);
            assert_eq!(prompt_text(&p).as_ref(), Some(&png), "{body}");
            assert!(p.doc.sel.is_none());
        }
    }
}

#[test]
fn a_pasted_jpeg_xl_past_the_budget_is_refused_before_reprise_decode_runs() {
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let mut ctx = test_ctx();
    let mut p = with_fake_helper(dir.path(), &format!("touch '{}'", ran.display()));
    // A codestream whose SizeHeader claims 20000x20000.
    let big = vec![0xff, 0x0a, 0xfc, 0x70, 0x22, 0x01];
    p.event(MAIN, Event::PastedImage(big), &mut ctx);
    assert_eq!(prompt_text(&p), Some(tr!("paste-failed")));
    assert!(!ran.exists());
}

#[test]
fn text_typed_in_the_box_lands_on_the_picture_when_clicked_outside() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Text);
    assert!(p.fonts.is_some());
    if p.families.is_empty() {
        reprisekit::pins::skipped("no fonts installed");
        return;
    }
    p.text.font.px = 20;
    drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
    assert_eq!(p.doc.text_box, Some(Rect::new(10, 10, 111, 31)));
    typed(&mut p, &mut ctx, "Hi");
    assert_eq!(p.text.edit.text(), "Hi");
    assert!(!p.doc.hist.can_undo());
    drag(&mut p, &mut ctx, (300, 300), (300, 300), BTN_LEFT);
    assert!(p.doc.text_box.is_none());
    let inked = (10..120)
        .flat_map(|x| (10..40).map(move |y| (x, y)))
        .filter(|&(x, y)| p.doc.img.get(x, y) != Some(WHITE))
        .count();
    assert!(inked > 20, "{inked} pixels of text");
    assert!(p.doc.hist.can_undo());
}

fn letter(ch: char) -> Event {
    Event::Key(KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
    })
}

#[test]
fn a_pick_in_the_fonts_bar_gives_the_keyboard_back_and_loses_no_typing() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
    p.event(FONTS, letter('H'), &mut ctx);
    assert_eq!(p.text.edit.text(), "H", "typing in the bar with no field picked reaches the text");
    let r = p.event(FONTS, alt('b'), &mut ctx);
    assert!(p.text.font.bold);
    assert_eq!(r.raise, None, "the keyboard stays where it presses a box");
    p.event(FONTS, key(keysym::TAB, false), &mut ctx);
    p.fonts.as_mut().unwrap().focus_id("size");
    p.event(FONTS, key(keysym::F4, false), &mut ctx);
    assert!(p.fonts.as_ref().unwrap().popup_open());
    p.event(FONTS, key(keysym::DOWN, false), &mut ctx);
    let r = p.event(FONTS, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(p.text.font.px, 18, "the size after 16");
    assert_eq!(r.raise, Some(MAIN));
    p.event(FONTS, letter('i'), &mut ctx);
    assert_eq!(p.text.edit.text(), "Hi", "nor is what comes before it moves");
    p.fonts.as_mut().unwrap().focus_id("size");
    p.event(FONTS, key(keysym::F4, false), &mut ctx);
    let r = p.event(FONTS, key(keysym::ESCAPE, false), &mut ctx);
    assert!(!p.fonts.as_ref().unwrap().popup_open());
    assert_eq!(r.raise, Some(MAIN));
    p.event(FONTS, letter('g'), &mut ctx);
    let r = p.event(FONTS, key(keysym::ESCAPE, false), &mut ctx);
    assert_eq!(r.raise, Some(MAIN));
    assert!(p.doc.text_box.is_some());
    assert_eq!(p.text.edit.text(), "Hig", "Escape leaves the text");
}

#[test]
fn tab_in_the_untouched_fonts_bar_goes_on_from_the_tool_that_opened_it() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    p.tool_focus = Tool::Text as usize;
    p.event(MAIN, key(keysym::SPACE, false), &mut ctx);
    assert!(p.fonts.is_some());
    for at in [KeysIn::Options, KeysIn::Colors] {
        p.event(FONTS, key(keysym::TAB, false), &mut ctx);
        assert_eq!(p.keys_in, at);
        assert_eq!(p.fonts.as_ref().unwrap().focus(), None);
    }
    p.event(FONTS, key(keysym::TAB, false), &mut ctx);
    assert!(p.fonts.as_ref().unwrap().focus().is_some(), "the bar comes after the swatches");
}

#[test]
fn a_second_click_on_an_arrow_of_the_fonts_bar_gives_the_keyboard_back() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
    for field in ["family", "size"] {
        let r = p.fonts.as_ref().unwrap().rect(field).unwrap();
        let (x, y) = (r.right() - 6, r.y + r.height / 2);
        p.event(FONTS, press(x, y, BTN_LEFT), &mut ctx);
        p.event(FONTS, release(x, y, BTN_LEFT), &mut ctx);
        assert!(p.fonts.as_ref().unwrap().popup_open(), "{field}");
        let reply = p.event(FONTS, press(x, y, BTN_LEFT), &mut ctx);
        p.event(FONTS, release(x, y, BTN_LEFT), &mut ctx);
        assert!(!p.fonts.as_ref().unwrap().popup_open(), "{field}");
        assert_eq!(reply.raise, Some(MAIN), "{field}");
        p.event(FONTS, letter('7'), &mut ctx);
    }
    assert_eq!(p.text.edit.text(), "77");
    assert_eq!(p.text.font, textbox::Font::default());
}

#[test]
fn a_zoom_key_in_the_fonts_bar_zooms_by_the_main_windows_size() {
    let zoomed = |win: WinId, sym: u32| {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(2400, 1800, WHITE);
        pick(&mut p, &mut ctx, Tool::Text);
        if win == FONTS {
            ctx.size = dialogs::FONTS_CLIENT;
        }
        let size = ctx.size;
        p.event(win, key(sym, true), &mut ctx);
        assert_eq!(ctx.size, size);
        (p.zoom, p.scroll.across.top, p.scroll.down.top)
    };
    for (sym, from) in [(0x31, "fit"), (keysym::KP_ADD, "in")] {
        assert_eq!(zoomed(FONTS, sym), zoomed(MAIN, sym), "{from}");
    }
}

#[test]
fn shift_let_go_in_another_window_no_longer_squares_a_shape() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Rect);
    let bottom = |p: &Paint| {
        let shown = p.doc.composite(p.doc.img.bounds());
        (1..40).find(|&y| shown.get(10, y) == Some(BLACK))
    };
    let l = p.lay(&ctx);
    let (from, to) = (at(&p, &l, 0, 0), at(&p, &l, 20, 5));
    p.event(MAIN, key(keysym::SHIFT_L, false), &mut ctx);
    p.event(MAIN, ctrl_shift(0x53), &mut ctx);
    let up = KeyInput { sym: keysym::SHIFT_L, utf8: None, mods: Mods::default(), edit: None };
    p.event(SAVEAS, Event::KeyUp(up), &mut ctx);
    p.event(SAVEAS, Event::CloseRequest, &mut ctx);
    p.event(MAIN, press(from.0, from.1, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(to.0, to.1), &mut ctx);
    assert_eq!(bottom(&p), Some(5), "on the way");
    p.event(MAIN, release(to.0, to.1, BTN_LEFT), &mut ctx);
    assert_eq!(bottom(&p), Some(5));

    p.event(MAIN, key(0x7a, true), &mut ctx);
    p.event(MAIN, press(from.0, from.1, BTN_LEFT), &mut ctx);
    p.event(MAIN, key(keysym::SHIFT_L, false), &mut ctx);
    p.event(MAIN, motion(to.0, to.1), &mut ctx);
    repriseapp::cover(&mut p, MAIN, &ctx);
    assert_eq!(bottom(&p), Some(20), "a square stays one under a box that opens");
}

#[test]
fn text_shows_the_picture_between_its_letters_unless_opaque_background_is_ticked() {
    reprisekit::pins::fonts();
    const SKY: u32 = 0xFF80_C0FF;
    for opaque in [false, true] {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(200, 100, SKY);
        pick(&mut p, &mut ctx, Tool::Text);
        if opaque {
            p.event(FONTS, alt('o'), &mut ctx);
        }
        drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
        typed(&mut p, &mut ctx, "Hi😀");
        let all = p.doc.img.bounds();
        let preview = p.shown(all, false);
        drag(&mut p, &mut ctx, (180, 90), (180, 90), BTN_LEFT);
        assert!(p.doc.text_box.is_none());
        assert!(p.doc.img == preview, "the open box shows what lands");
        let ground = if opaque { WHITE } else { SKY };
        assert_eq!(p.doc.img.get(110, 35), Some(ground), "opaque: {opaque}");
        assert!(p.doc.img.px.contains(&BLACK), "the letters are there");
        let yellow = |p: &u32| (p >> 16) & 0xFF > 0xC0 && p & 0xFF < 0x60;
        assert!(p.doc.img.px.iter().any(yellow), "the emoji keeps its colours");
    }
}

#[test]
fn a_size_typed_in_the_fonts_bar_sets_the_text_and_a_bad_one_goes_back() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(600, 450, WHITE);
    pick(&mut p, &mut ctx, Tool::Text);
    let field = p.fonts.as_ref().unwrap().rect("size").unwrap();
    let (x, y) = (field.x + 4, field.y + field.height / 2);
    p.event(FONTS, press(x, y, BTN_LEFT), &mut ctx);
    p.event(FONTS, release(x, y, BTN_LEFT), &mut ctx);
    for ch in "300".chars() {
        p.event(FONTS, letter(ch), &mut ctx);
    }
    assert_eq!(p.text.font.px, 300, "a click selects the old number");
    let r = p.event(FONTS, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(r.raise, Some(MAIN));
    drag(&mut p, &mut ctx, (10, 10), (590, 440), BTN_LEFT);
    typed(&mut p, &mut ctx, "H");
    p.commit_text();
    let inked = |y: i32| (0..600).any(|x| p.doc.img.get(x, y) != Some(WHITE));
    let tall = (0..450).filter(|&y| inked(y)).count();
    assert!(tall > 200, "an H of size 300 is {tall} px tall");

    let shown = |p: &Paint| p.fonts.as_ref().unwrap().combo("size").unwrap().text().to_string();
    for (typed, px) in [("0", 300), ("1200", 999), ("x", 999)] {
        p.fonts.as_mut().unwrap().focus_id("size");
        for ch in typed.chars() {
            p.event(FONTS, letter(ch), &mut ctx);
        }
        p.event(FONTS, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(p.text.font.px, px, "{typed}");
        assert_eq!(shown(&p), px.to_string(), "{typed}");
    }
}

#[test]
fn a_click_on_the_size_with_a_list_open_leaves_the_keyboard_there() {
    reprisekit::pins::fonts();
    for list in ["family", "size"] {
        let (mut p, mut ctx) = fresh();
        pick(&mut p, &mut ctx, Tool::Text);
        drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
        let bar = p.fonts.as_ref().unwrap();
        let (open, size) = (bar.rect(list).unwrap(), bar.rect("size").unwrap());
        let y = size.y + size.height / 2;
        for (x, shown) in [(open.right() - 6, true), (size.x + 4, false)] {
            let press = p.event(FONTS, press(x, y, BTN_LEFT), &mut ctx);
            let release = p.event(FONTS, release(x, y, BTN_LEFT), &mut ctx);
            assert_eq!(p.fonts.as_ref().unwrap().popup_open(), shown, "{list}");
            assert_eq!((press.raise, release.raise), (None, None), "{list}");
        }
        for ch in "250".chars() {
            p.event(FONTS, letter(ch), &mut ctx);
        }
        let r = p.event(FONTS, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(r.raise, Some(MAIN), "{list}");
        let want = textbox::Font { px: 250, ..textbox::Font::default() };
        assert_eq!(p.text.font, want, "{list}");
        assert_eq!(p.text.edit.text(), "", "{list}");
    }
}

#[test]
fn a_long_font_name_leaves_the_size_whole() {
    use reprisekit::controls::combo;
    let short = reprisekit::interfaces::overflows(|_, theme, text| {
        let font = textbox::Font {
            family: "Long".repeat(15),
            px: textbox::MAX_SIZE,
            ..textbox::Font::default()
        };
        let f = dialogs::fonts_form(std::slice::from_ref(&font.family), &font);
        let px = theme.fonts.size_px;
        f.drawn_with(&theme.paint());
        f.overflows(text, px);
        let [family, size, bold] = ["family", "size", "bold"].map(|id| f.rect(id).unwrap());
        let c = f.combo("size").unwrap();
        let field = combo::layout(c, size, &theme.controls()).text;
        let digits = text.measure(c.text(), false, px);
        [
            ("size", digits - field.width),
            ("family", family.right() - size.x),
            ("bold", size.right() - bold.x),
        ]
        .into_iter()
        .filter(|&(_, over)| over > 0)
        .map(|(id, over)| ("fonts".to_string(), id, over))
        .collect()
    });
    assert!(short.is_empty(), "{}", short.join("\n"));
}

#[test]
fn a_shift_pick_in_the_text_box_is_the_primary_selection_and_a_middle_click_pastes() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Text);
    if p.families.is_empty() {
        reprisekit::pins::skipped("no fonts installed");
        return;
    }
    drag(&mut p, &mut ctx, (10, 10), (120, 40), BTN_LEFT);
    p.event(MAIN, Event::Pasted("Hi there".into()), &mut ctx);
    let held = |sym, edit| KeyInput { sym, utf8: None, mods: Mods::SHIFT, edit };
    let home = reprisekit::textedit::key_for(keysym::HOME, false, true, None);
    let r = p.event(MAIN, Event::Key(held(keysym::HOME, home)), &mut ctx);
    assert_eq!(r.copy_primary, None, "a held Shift offers nothing yet");
    let r = p.event(MAIN, Event::KeyUp(held(keysym::SHIFT_L, None)), &mut ctx);
    assert_eq!(r.copy_primary.as_deref(), Some("Hi there"));
    let l = p.lay(&ctx);
    let inside = at(&p, &l, 110, 20);
    let r = p.event(MAIN, press(inside.0, inside.1, BTN_MIDDLE), &mut ctx);
    assert!(r.paste_primary);
    p.event(MAIN, Event::PastedPrimary("!".into()), &mut ctx);
    assert_eq!(p.text.edit.text(), "Hi there!", "where it was pressed, over no pick");
    let outside = at(&p, &l, 140, 60);
    let r = p.event(MAIN, press(outside.0, outside.1, BTN_MIDDLE), &mut ctx);
    assert!(!r.paste_primary, "a middle press off the box asks nothing");
    p.tool = Tool::Pencil;
    let r = p.event(MAIN, press(inside.0, inside.1, BTN_MIDDLE), &mut ctx);
    assert!(!r.paste_primary, "nor one with another tool");
}

#[test]
fn the_mouse_places_the_caret_and_picks_text_in_the_text_box() {
    reprisekit::pins::fonts();
    for zoom in [view::ACTUAL, Zoom::times(2)] {
        let (mut p, mut ctx) = fresh();
        pick(&mut p, &mut ctx, Tool::Text);
        p.zoom = zoom;
        drag(&mut p, &mut ctx, (10, 10), (120, 60), BTN_LEFT);
        p.event(MAIN, Event::Pasted("cat\nis".into()), &mut ctx);
        let place = |p: &mut Paint, line, col| {
            let kept = p.text.edit.clone();
            p.text.edit.place(reprisekit::controls::multiedit::Pos { line, col }, false);
            let caret = p.text.caret(110);
            p.text.edit = kept;
            (10 + caret.x, 10 + caret.y + caret.height / 2)
        };
        // Apart in time, so that two make no double click.
        let mut time = 0;
        let mut press_at = |p: &mut Paint, ctx: &mut Ctx, to: (i32, i32), apart, shift| {
            time += apart;
            let (x, y) = at(p, &p.lay(ctx), to.0, to.1);
            let (button, mods) = (BTN_LEFT, Mods { shift, ..Mods::default() });
            p.event(MAIN, Event::Pointer(PointerInput::Press { x, y, button, time, mods }), ctx);
        };
        let let_go = |p: &mut Paint, ctx: &mut Ctx, to: (i32, i32)| {
            let (x, y) = at(p, &p.lay(ctx), to.0, to.1);
            p.event(MAIN, motion(x, y), ctx);
            p.event(MAIN, release(x, y, BTN_LEFT), ctx).copy_primary
        };
        let to = place(&mut p, 0, 1);
        press_at(&mut p, &mut ctx, to, 5000, false);
        assert_eq!(let_go(&mut p, &mut ctx, to), None);
        p.event(MAIN, letter('h'), &mut ctx);
        assert_eq!(p.text.edit.text(), "chat\nis");

        let sheet = p.doc.img.bounds();
        let plain = p.shown(sheet, false);
        let (from, to) = (place(&mut p, 0, 2), place(&mut p, 1, 1));
        press_at(&mut p, &mut ctx, from, 5000, false);
        assert_eq!(let_go(&mut p, &mut ctx, from), None);
        press_at(&mut p, &mut ctx, to, 5000, true);
        assert_eq!(let_go(&mut p, &mut ctx, to).as_deref(), Some("at\ni"), "Shift+click");
        press_at(&mut p, &mut ctx, from, 5000, false);
        assert_eq!(let_go(&mut p, &mut ctx, to).as_deref(), Some("at\ni"), "a drag");
        let picked = p.shown(sheet, false);
        let differs = |x: i32, y: i32| picked.get(x, y) != plain.get(x, y);
        assert!(differs(from.0, from.1) && differs(to.0 - 1, to.1), "both rows show the pick");
        assert!(!differs(from.0 - 1, from.1) && !differs(to.0, to.1), "and nothing beside it");
        let edit = Some(reprisekit::textedit::EditKey::Delete { word: false });
        let delete = KeyInput { sym: keysym::DELETE, utf8: None, mods: Mods::default(), edit };
        p.event(MAIN, Event::Key(delete), &mut ctx);
        assert_eq!(p.text.edit.text(), "chs");

        let plain = p.shown(sheet, false);
        let to = place(&mut p, 0, 1);
        press_at(&mut p, &mut ctx, to, 5000, false);
        assert_eq!(let_go(&mut p, &mut ctx, to), None);
        press_at(&mut p, &mut ctx, to, 0, false);
        assert_eq!(let_go(&mut p, &mut ctx, (100, 50)).as_deref(), Some("chs"), "a double click");

        press_at(&mut p, &mut ctx, (150, 80), 5000, false);
        assert!(p.doc.text_box.is_none());
        assert!(p.doc.img.px == plain.px, "the picture gets the text without the pick");
    }
}

#[test]
fn attributes_size_the_canvas_and_refuse_a_bad_number() {
    let (mut p, mut ctx) = fresh();
    p.command(menu::title::IMAGE, menu::row::ATTRIBUTES, &ctx);
    let f = &mut p.dialog.as_mut().unwrap().1;
    set_edit(f, "width", "64");
    set_edit(f, "height", "0");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.dialog.is_some() && !p.prompt.is_empty());
    p.prompt.close();
    set_edit(&mut p.dialog.as_mut().unwrap().1, "height", "32");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.dialog.is_none());
    assert_eq!((p.doc.img.w, p.doc.img.h), (64, 32));
}

#[test]
fn typing_replaces_the_number_a_size_field_opens_on_and_a_refused_one() {
    let (mut p, mut ctx) = fresh();
    p.command(menu::title::IMAGE, menu::row::ATTRIBUTES, &ctx);
    let enter = |p: &mut Paint, ctx: &mut Ctx, s: &str| {
        for ch in s.chars() {
            p.event(DIALOG, letter(ch), ctx);
        }
    };
    enter(&mut p, &mut ctx, "0");
    p.event(DIALOG, key(keysym::TAB, false), &mut ctx);
    enter(&mut p, &mut ctx, "128");
    p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(prompt_text(&p), Some(tr!("bad-width", max = dialogs::MAX_SIDE)));
    p.prompt.close();
    enter(&mut p, &mut ctx, "64");
    p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (64, 128));
}

/// The middle of the picture's sizing handle `h`.
fn handle_point(p: &Paint, ctx: &Ctx, h: sizehandles::Handle) -> (i32, i32) {
    let r = p.handles(&p.lay(ctx)).rect(h);
    (r.x + r.width / 2, r.y + r.height / 2)
}

#[test]
fn the_corner_handle_grows_the_picture_into_the_background_colour_and_undo_takes_it_back() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    p.doc.img.set(0, 0, BLACK);
    p.doc.img.set(39, 29, BLACK);
    p.doc.secondary = 0xFFFF_0000;
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Corner);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(x + 20, y + 10), &mut ctx);
    let l = p.lay(&ctx);
    assert_eq!(p.status(&l, &ctx).unwrap().0.panels[2].text, "60x40");
    assert_eq!((p.doc.img.w, p.doc.img.h), (40, 30), "the size waits for the release");
    p.event(MAIN, release(x + 20, y + 10, BTN_LEFT), &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (60, 40));
    assert_eq!(p.doc.img.get(0, 0), Some(BLACK), "the picture keeps its top-left");
    assert_eq!(p.doc.img.get(39, 29), Some(BLACK));
    assert_eq!(p.doc.img.get(59, 39), Some(0xFFFF_0000), "new area is the background");
    assert!(p.doc.dirty);
    p.command(menu::title::EDIT, menu::row::UNDO, &ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (40, 30));
    assert_eq!(p.doc.img.get(39, 29), Some(BLACK));
}

#[test]
fn the_edge_handles_move_one_side_at_the_zoom_and_escape_drops_the_drag() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    p.zoom = Zoom::times(2);
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Right);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(x - 20, y + 50), &mut ctx);
    p.event(MAIN, release(x - 20, y + 50, BTN_LEFT), &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (30, 30), "two window px a picture px");

    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Bottom);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(x + 50, y + 10), &mut ctx);
    p.event(MAIN, key(0xff1b, false), &mut ctx);
    assert!(p.sizing.is_none());
    p.event(MAIN, release(x + 50, y + 10, BTN_LEFT), &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (30, 30), "Escape keeps the size");
    assert_eq!(p.doc.hist.depth(), 1, "only the first drag is a step");
}

#[test]
fn a_sizing_handle_shows_its_arrow_over_it_and_through_its_drag() {
    use reprisekit::pointer::Shape;
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Bottom);
    assert_eq!(p.event(MAIN, motion(x, y), &mut ctx).pointer, Shape::SResize);
    assert_eq!(
        p.event(MAIN, motion(x - 5, y - 10), &mut ctx).pointer,
        Shape::Default,
        "on the picture"
    );
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    let reply = p.event(MAIN, motion(x + 30, y + 12), &mut ctx);
    assert_eq!(reply.pointer, Shape::SResize, "off the handle");
    let l = p.lay(&ctx);
    let (px, py) = p.to_picture(&l, x + 30, y + 12);
    assert_eq!(p.status(&l, &ctx).unwrap().0.panels[1].text, format!("{px},{py}"));
}

#[test]
fn a_sizing_drag_resting_past_the_view_scrolls_it_and_grows_the_picture_past_the_window() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Right);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    let edge = p.lay(&ctx).view.right();
    let reply = p.event(MAIN, motion(edge + 10, y), &mut ctx);
    assert!(reply.tick, "past the edge the view starts following");
    let reached = p.sizing.unwrap().size.0;
    let under = p.lay(&ctx).origin.0 + reached - (edge + 10);
    let mut ticks = 0;
    while p.sizing.unwrap().size.0 <= ctx.size.0 && p.event(MAIN, Event::Tick, &mut ctx).tick {
        ticks += 1;
    }
    let grown = p.sizing.unwrap().size.0;
    assert!(grown > ctx.size.0, "{grown} past the {} px window", ctx.size.0);
    assert_eq!(
        grown,
        reached + 11 * ticks,
        "a tick scrolls as far as the pointer rests past the edge"
    );
    assert_eq!(
        p.lay(&ctx).origin.0 + grown - (edge + 10),
        under,
        "the outline's edge stays where it was under the pointer"
    );
    p.event(MAIN, release(edge + 10, y, BTN_LEFT), &mut ctx);
    assert_eq!(p.doc.img.w, grown);
}

#[test]
fn the_wheel_scrolls_down_and_leaves_a_picture_that_is_only_too_wide() {
    let (mut p, mut ctx) = fresh();
    let mut turned = |h| {
        p.doc.img = Bitmap::new(2000, h, WHITE);
        let Rect { x, y, .. } = p.lay(&ctx).view;
        p.event(MAIN, Event::Pointer(PointerInput::Scroll { x, y, rows: 1 }), &mut ctx);
        p.scroll.offset()
    };
    assert_eq!(turned(40), (0, 0));
    let (across, down) = turned(1600);
    assert!(across == 0 && down > 0, "{across} across, {down} down");
}

#[test]
fn ctrl_and_the_wheel_zoom_and_hold_the_point_under_the_pointer() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(2000, 1600, WHITE);
    p.zoom_to(Zoom::times(2), Some((900, 700)), &ctx);
    let l = p.lay(&ctx);
    let (x, y) = (l.view.x + 30, l.view.y + 40);
    let under = p.to_picture(&l, x, y);
    ctx.ctrl_held = true;
    for (rows, zoom) in [(-3, 3), (-1, 3), (3, 2)] {
        p.event(MAIN, Event::Pointer(PointerInput::Scroll { x, y, rows }), &mut ctx);
        let at = p.to_picture(&p.lay(&ctx), x, y);
        assert_eq!((p.zoom, at), (Zoom::times(zoom), under), "{rows} rows");
    }
}

/// Replaces the whole of the focused field.
fn retype(p: &mut Paint, ctx: &mut Ctx, s: &str) {
    let edit = |k: reprisekit::textedit::EditKey| {
        Event::Key(KeyInput { sym: 0, utf8: None, mods: Mods::default(), edit: Some(k) })
    };
    p.event(DIALOG, edit(reprisekit::textedit::EditKey::SelectAll), ctx);
    p.event(DIALOG, edit(reprisekit::textedit::EditKey::Insert(s.into())), ctx);
}

#[test]
fn resize_keeps_the_proportions_and_takes_pixels() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(400, 300, WHITE);
    p.open_dialog(dialogs::Kind::Stretch);
    let field = |p: &Paint, id: &str| p.dialog.as_ref().unwrap().1.edit_text(id).to_string();
    retype(&mut p, &mut ctx, "50");
    assert_eq!(field(&p, "resize-v"), "50", "Horizontal opens with the keyboard, Vertical follows");

    p.event(DIALOG, alt('i'), &mut ctx);
    assert_eq!(
        (field(&p, "resize-h"), field(&p, "resize-v")),
        ("200".into(), "150".into()),
        "Pixels turns both fields into pixels"
    );
    p.event(DIALOG, alt('v'), &mut ctx);
    retype(&mut p, &mut ctx, "60");
    assert_eq!(field(&p, "resize-h"), "80");

    p.event(DIALOG, alt('m'), &mut ctx);
    p.event(DIALOG, alt('h'), &mut ctx);
    retype(&mut p, &mut ctx, "100");
    assert_eq!(field(&p, "resize-v"), "60", "unticked, Vertical stays");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (100, 60));
}

#[test]
fn resize_fields_stay_in_range_and_round_as_they_preview() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(3, 3, WHITE);
    p.open_dialog(dialogs::Kind::Stretch);
    let field = |p: &Paint, id: &str| p.dialog.as_ref().unwrap().1.edit_text(id).to_string();
    p.event(DIALOG, alt('i'), &mut ctx);
    p.event(DIALOG, alt('h'), &mut ctx);
    retype(&mut p, &mut ctx, &i64::MAX.to_string());
    assert_eq!(field(&p, "resize-v"), "8192000", "a huge number is read capped");
    retype(&mut p, &mut ctx, "100");
    p.event(DIALOG, alt('p'), &mut ctx);
    assert_eq!(
        (field(&p, "resize-h"), field(&p, "resize-v")),
        ("500".into(), "500".into()),
        "a percentage past what OK takes is capped"
    );
    p.event(DIALOG, alt('h'), &mut ctx);
    retype(&mut p, &mut ctx, "150");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (5, 5), "150% of 3 rounds to 5");
}

#[test]
fn a_skew_past_the_largest_picture_is_refused_and_changes_nothing() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(1920, 1080, WHITE);
    p.open_dialog(dialogs::Kind::Stretch);
    let f = &mut p.dialog.as_mut().unwrap().1;
    set_edit(f, "skew-h", "89");
    set_edit(f, "skew-v", "89");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.dialog.is_some());
    assert_eq!(
        p.prompt.up().map(|(b, _)| b.fields.text.as_str()),
        Some("The picture would be more than 16,384 pixels wide or high.")
    );
    assert_eq!((p.doc.img.w, p.doc.img.h), (1920, 1080));
    assert!(!p.doc.dirty);
}

#[test]
fn a_covered_window_ends_a_stroke_where_it_is_and_commits_it() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Pencil);
    let l = p.lay(&ctx);
    let (a, b, c) = (at(&p, &l, 1, 3), at(&p, &l, 6, 3), at(&p, &l, 12, 3));
    p.event(MAIN, press(a.0, a.1, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(b.0, b.1), &mut ctx);
    repriseapp::cover(&mut p, MAIN, &ctx);
    p.event(MAIN, motion(c.0, c.1), &mut ctx);
    assert_eq!(p.doc.img.get(6, 3), Some(BLACK), "the stroke reaches x 6");
    assert_eq!(p.doc.img.get(7, 3), Some(WHITE), "and stops there");
    p.event(MAIN, key(0x7a, true), &mut ctx);
    assert_eq!(p.doc.img.get(3, 3), Some(WHITE), "Ctrl+Z takes the stroke back");
}

#[test]
fn a_saved_picture_reads_back_and_clears_the_changes_and_the_log_off_hold() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Pencil);
    assert!(p.unsaved.lock().unwrap().is_none());
    drag(&mut p, &mut ctx, (1, 1), (6, 1), BTN_LEFT);
    assert!(p.unsaved.lock().unwrap().is_some(), "a stroke holds off a log off");
    p.path = Some("/run/user/1000/gvfs/smb-share:server=nas,share=public/logo.png".into());
    assert_eq!(p.holds_log_off().unwrap(), "The picture in public on nas has unsaved changes");
    let path = dir.path().join("drawing.png");
    p.path = Some(path.clone());
    assert_eq!(p.title(), "*drawing.png - Paint");
    p.event(MAIN, key(0x73, true), &mut ctx);
    assert!(!p.doc.dirty);
    assert_eq!(p.title(), "drawing.png - Paint");
    assert!(p.unsaved.lock().unwrap().is_none());
    let again = Paint::new(Some(path));
    assert_eq!(again.doc.img, p.doc.img);
    assert_eq!(again.title(), "drawing.png - Paint");
}

#[test]
fn ctrl_shift_s_opens_save_as_and_leaves_the_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = edited_picture(dir.path(), &mut ctx);
    let path = dir.path().join("drawing.png");
    p.path = Some(path.clone());
    p.event(MAIN, key(0x73, true), &mut ctx);
    assert!(p.saveas.is_none() && !p.doc.dirty, "Ctrl+S saves in place");
    let saved = std::fs::read(&path).unwrap();
    drag(&mut p, &mut ctx, (2, 6), (8, 6), BTN_LEFT);
    p.event(MAIN, ctrl_shift(0x53), &mut ctx);
    assert!(p.saveas.is_some());
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    assert!(p.doc.dirty);
    let MenuItem::Entry { shortcut, .. } = &p.bar.menus[menu::title::FILE][menu::row::SAVE_AS]
    else {
        panic!("Save As is a row");
    };
    assert_eq!(shortcut.as_deref(), Some("Ctrl+Shift+S"));
}

#[test]
fn ctrl_shift_z_redoes() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = edited_picture(dir.path(), &mut ctx);
    let drawn = p.doc.img.clone();
    p.event(MAIN, key(0x7a, true), &mut ctx);
    assert_ne!(p.doc.img, drawn, "Ctrl+Z undoes");
    p.event(MAIN, ctrl_shift(0x5a), &mut ctx);
    assert_eq!(p.doc.img, drawn);
}

#[test]
fn new_on_a_changed_picture_asks_first() {
    let (mut p, mut ctx) = fresh();
    drag(&mut p, &mut ctx, (1, 1), (6, 1), BTN_LEFT);
    p.event(MAIN, key(0x6e, true), &mut ctx);
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::New));
    answer(&mut p, Some(1));
    assert!(!p.doc.dirty && !p.doc.hist.can_undo());
    assert_eq!(p.doc.img.get(3, 1), Some(WHITE));
}

fn prompt_up(p: &Paint) -> Option<(Prompt, WinId)> {
    Some((p.prompt.up()?.1.clone(), p.prompt.win()?))
}

/// A changed picture saved at `dir`/drawing.png.
fn changed_picture(dir: &Path, ctx: &mut Ctx) -> Paint {
    let mut p = Paint::new(None);
    pick(&mut p, ctx, Tool::Pencil);
    drag(&mut p, ctx, (1, 1), (6, 1), BTN_LEFT);
    p.path = Some(dir.join("drawing.png"));
    p
}

#[test]
fn a_draw_failure_and_save_changes_show_in_turn_and_yes_still_quits() {
    for failure_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = test_ctx();
        let mut p = changed_picture(dir.path(), &mut ctx);
        if failure_first {
            p.draw_failed("no memory");
        }
        p.command(menu::title::FILE, p.menu_files.exit_row(), &ctx);
        if failure_first {
            let (what, win) = prompt_up(&p).expect("a prompt is up");
            assert_eq!(what, Prompt::Error);
            assert!(!p.event(win, key(0xff0d, false), &mut ctx).quit);
        } else {
            p.draw_failed("no memory");
        }
        let (what, win) = prompt_up(&p).expect("Save changes is up");
        assert_eq!(what, Prompt::SaveChanges(Then::Quit), "failure first: {failure_first}");
        let reply = p.event(win, key(0xff0d, false), &mut ctx);
        assert!(reply.quit, "Yes saves and quits, failure first: {failure_first}");
        assert!(dir.path().join("drawing.png").exists());
    }
}

/// A stroke and no file; `emergency` writes to `dir`.
fn edited_picture(dir: &Path, ctx: &mut Ctx) -> Paint {
    let mut p = Paint::new(None);
    p.rescue_dir = Some(dir.to_path_buf());
    pick(&mut p, ctx, Tool::Pencil);
    drag(&mut p, ctx, (1, 1), (6, 4), BTN_LEFT);
    p
}

impl Paint {
    /// As process `pid` left it.
    fn keep_for_recovery(&self, dir: &Path, pid: u32, stem: &str) {
        let bytes =
            file::encode(&self.doc.img, &crate::files::RECOVERY, None).expect("encoded").bytes;
        std::fs::create_dir_all(dir).expect("mkdir");
        std::fs::write(dir.join(format!("recovery-{pid}-{stem}.png")), bytes).expect("written");
    }
}

fn recovery_files(dir: &Path) -> Vec<PathBuf> {
    let found = reprisefs::recovery::claim_found(dir, "png");
    found.iter().map(|claim| claim.path().to_path_buf()).collect()
}

#[test]
fn emergency_with_an_edited_picture_writes_a_recovery_file_with_its_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = edited_picture(dir.path(), &mut ctx);
    p.emergency();
    let kept = recovery_files(dir.path());
    assert_eq!(kept.len(), 1);
    assert_eq!(file::load(&kept[0]).unwrap(), p.doc.img);
}

#[test]
fn a_log_off_is_told_that_the_picture_is_kept_once_it_is_written_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("recovery");
    let mut ctx = test_ctx();
    let mut p = edited_picture(&dir, &mut ctx);
    let asked = |p: &mut Paint, ctx: &mut Ctx| {
        p.ending.store(true, Ordering::Relaxed);
        p.event(MAIN, Event::Wake, ctx);
        p.unsaved.lock().unwrap().clone().unwrap_or_default()
    };
    let (unsaved, kept) = ("The picture has unsaved changes", "Kept: the unsaved picture");
    assert_eq!(p.holds_log_off().unwrap(), unsaved);
    assert!(!dir.exists(), "no log off asked yet");
    assert_eq!(asked(&mut p, &mut ctx), kept);

    drag(&mut p, &mut ctx, (2, 7), (9, 7), BTN_LEFT);
    assert_eq!(p.holds_log_off().unwrap(), unsaved, "the file has the picture from before");
    assert_eq!(asked(&mut p, &mut ctx), kept);
    let files = reprisefs::recovery::found(&dir, "png");
    let [file] = &files[..] else { panic!("{files:?}") };
    assert_eq!(file::load(file).unwrap(), p.doc.img);

    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (60, 40), BTN_LEFT);
    typed(&mut p, &mut ctx, "A");
    assert_eq!(asked(&mut p, &mut ctx), unsaved, "the file lacks the text");
    assert!(!p.text.is_empty(), "and Cancel finds it still open");
    p.event(MAIN, key(0xff1b, false), &mut ctx);
    pick(&mut p, &mut ctx, Tool::Pencil);

    p.rescue_dir = Some(file.join("no folder"));
    drag(&mut p, &mut ctx, (2, 9), (9, 9), BTN_LEFT);
    assert_eq!(asked(&mut p, &mut ctx), unsaved, "the write failed");

    p.event(MAIN, key(0x7a, true), &mut ctx);
    p.event(MAIN, key(0x7a, true), &mut ctx);
    assert!(file.exists());
    p.event(MAIN, key(0x7a, true), &mut ctx);
    assert_eq!(asked(&mut p, &mut ctx), "");
    assert!(!file.exists(), "nothing is unsaved after the last undo");
}

#[test]
fn emergency_with_a_saved_or_untouched_picture_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.rescue_dir = Some(dir.path().to_path_buf());
    p.emergency();
    let mut p = edited_picture(dir.path(), &mut ctx);
    p.path = Some(dir.path().join("drawing.png"));
    p.event(MAIN, key(0x73, true), &mut ctx);
    p.emergency();
    assert!(recovery_files(dir.path()).is_empty());
}

#[test]
fn yes_on_the_recovered_question_opens_the_picture_unsaved_and_a_save_removes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = edited_picture(dir.path(), &mut ctx);
    p.emergency();
    let kept = recovery_files(dir.path());

    let mut next = Paint::new(None);
    next.rescue_dir = Some(dir.path().to_path_buf());
    next.offer_recovered();
    let (what, win) = prompt_up(&next).expect("the question is up");
    assert_eq!(what, Prompt::Recovered(kept[0].clone()));
    let when = reprisefs::recovery::kept_at(&kept[0]);
    let held = format!("Kept: Untitled ({when})");
    assert_eq!(next.holds_log_off(), Some(held));
    let away = dir.path().join("away");
    std::fs::rename(&kept[0], &away).unwrap();
    assert_eq!(next.holds_log_off(), None, "the file is gone");
    std::fs::rename(&away, &kept[0]).unwrap();
    next.event(win, key(0xff0d, false), &mut ctx);
    assert!(next.prompt.is_empty());
    assert_eq!(next.doc.img, p.doc.img);
    assert_eq!(next.path, None);
    assert!(next.doc.dirty);
    assert_eq!(next.holds_log_off().unwrap(), "Kept: the unsaved picture");
    assert!(kept[0].exists());

    next.path = Some(dir.path().join("saved.png"));
    next.event(MAIN, key(0x73, true), &mut ctx);
    assert!(!kept[0].exists());
}

#[test]
fn an_unsaved_picture_of_a_file_on_an_encrypted_drive_stays_there_or_in_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("recovery");
    let runtime = reprisexdg::runtime_dir().expect("a test session");
    // What comes out of an archive on an encrypted drive lies in such a folder and counts as on it.
    let vault = runtime.folder("reprise-archives/paint-vault");
    let mut ctx = test_ctx();
    let kept = |mut p: Paint, folder: &Path| {
        p.doc.dirty = true;
        p.emergency();
        drop(p);
        let kept = recovery_files(&dir);
        let folders = kept.iter().map(|file| reprisefs::recovery::at(file));
        let folders: Vec<_> = folders.map(|at| at.parent().unwrap().to_path_buf()).collect();
        assert_eq!(folders, [folder]);
    };
    let next = |ctx: &mut Ctx| {
        let mut p = Paint::new(None);
        p.rescue_dir = Some(dir.clone());
        p.offer_recovered();
        let win = prompt_up(&p).expect("the question is up").1;
        p.event(win, key(0xff0d, false), ctx);
        p
    };

    let mut saved = edited_picture(&dir, &mut ctx);
    saved.saveas_dialog();
    saved.saveas_driven(Driven::Picked(vault.join("a.png")));
    kept(saved, &vault);
    kept(next(&mut ctx), &vault);
    let mut last = next(&mut ctx);
    last.path = Some(tmp.path().join("saved.png"));
    last.event(MAIN, key(0x73, true), &mut ctx);
    let left = [&dir, &vault].map(|dir| std::fs::read_dir(dir).unwrap().count());
    assert_eq!(left, [0, 1], "only a.png");

    let mut opened = Paint::new(Some(vault.join("a.png")));
    opened.rescue_dir = Some(dir.clone());
    kept(opened, &vault);
    // Another program with this folder puts a link in its place while the question is up.
    let (link, mut asked) = (recovery_files(&dir).remove(0), Paint::new(None));
    let (hidden, away) = (reprisefs::recovery::at(&link), vault.join("away"));
    std::fs::rename(&hidden, &away).unwrap();
    std::os::unix::fs::symlink(vault.join("a.png"), &hidden).unwrap();
    asked.recovered_answered(link, Some(0));
    assert!(asked.rescued.is_none() && !asked.doc.dirty);
    std::fs::rename(&away, &hidden).unwrap();
    let mut blank = next(&mut ctx);
    blank.forget_rescued();
    blank.show(Doc::new(Bitmap::new(2, 2, WHITE)));
    kept(blank, &dir);
    next(&mut ctx).forget_rescued();

    let mut opened = Paint::new(Some(vault.join("a.png")));
    opened.rescue_dir = Some(dir.clone());
    kept(opened, &vault);
    let recovered = next(&mut ctx);
    std::fs::remove_dir_all(&vault).expect("lock the drive");
    kept(recovered, &runtime);
}

#[test]
fn a_recovery_file_one_paint_offers_or_holds_open_is_not_offered_by_another() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    edited_picture(dir.path(), &mut ctx).keep_for_recovery(dir.path(), 1, "cat");
    let kept = recovery_files(dir.path());
    let started = || {
        let mut p = Paint::new(None);
        p.rescue_dir = Some(dir.path().to_path_buf());
        p.offer_recovered();
        p
    };
    let mut first = started();
    let (what, win) = prompt_up(&first).expect("the question is up");
    assert_eq!(what, Prompt::Recovered(kept[0].clone()));
    assert!(started().prompt.is_empty(), "the first holds it while it asks");

    first.event(win, key(0xff0d, false), &mut ctx);
    assert_eq!(first.rescued, Some(kept[0].clone()));
    assert!(started().prompt.is_empty(), "nor while its picture is open");

    drop(first);
    assert_eq!(
        prompt_up(&started()).map(|(what, _)| what),
        Some(Prompt::Recovered(kept[0].clone()))
    );
}

#[test]
fn no_on_the_recovered_question_sends_the_picture_to_the_recycle_bin_and_offers_the_next() {
    let tmp = tempfile::tempdir().unwrap();
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let mut ctx = test_ctx();
    let picture = edited_picture(&dir, &mut ctx);
    picture.keep_for_recovery(&dir, 1, "cat");
    picture.keep_for_recovery(&dir, 2, "");
    let kept = recovery_files(&dir);
    assert_eq!(kept.len(), 2);

    let mut next = Paint::new(None);
    next.rescue_dir = Some(dir.clone());
    next.offer_recovered();
    next.prompt.up_mut().expect("the question").fields.default = 1;
    let win = next.prompt.win().unwrap();
    next.event(win, key(0xff0d, false), &mut ctx);
    assert_eq!(prompt_up(&next).map(|(what, _)| what), Some(Prompt::Recovered(kept[1].clone())));
    next.prompt.up_mut().expect("the question").fields.default = 1;
    let win = next.prompt.win().unwrap();
    next.event(win, key(0xff0d, false), &mut ctx);
    assert!(next.prompt.is_empty());
    assert!(!next.doc.dirty);
    assert_eq!(next.doc.img.get(3, 3), Some(WHITE));

    assert!(recovery_files(&dir).is_empty());
    let files = tmp.path().join("Trash/files");
    let mut binned: Vec<String> = std::fs::read_dir(&files)
        .expect("the bin")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    binned.sort();
    assert_eq!(binned[1], "cat (recovered).png");
    let dated = (binned[0].strip_prefix("Untitled "))
        .and_then(|n| n.strip_suffix(" (recovered).png"))
        .unwrap_or_else(|| panic!("Untitled with its date: {:?}", binned[0]));
    assert_eq!(dated.len(), "2026-11-26 14.05".len(), "{dated}");
    for name in &binned {
        let kept = file::load(&files.join(name)).expect("the picture is whole in the bin");
        assert_eq!(kept, picture.doc.img);
    }
}

#[test]
fn no_when_the_bin_refuses_the_picture_keeps_it_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    tmp.file("Trash", "a file where the bin would be");
    let dir = tmp.path().join("recovery");
    let mut ctx = test_ctx();
    edited_picture(&dir, &mut ctx).keep_for_recovery(&dir, 1, "cat");
    let kept = recovery_files(&dir);

    let mut next = Paint::new(None);
    next.rescue_dir = Some(dir.clone());
    next.offer_recovered();
    next.prompt.up_mut().expect("the question").fields.default = 1;
    let win = next.prompt.win().unwrap();
    next.event(win, key(0xff0d, false), &mut ctx);
    assert_eq!(recovery_files(&dir), kept);
    let text = &next.prompt.up_mut().expect("a box says so").fields.text;
    assert!(
        text.starts_with("The unsaved picture cat could not go to the Recycle Bin: ")
            && text.ends_with("Paint keeps it and offers it again at the next start."),
        "{text}"
    );
}

#[test]
fn each_recovered_question_names_its_picture_and_counts_them() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let mut ctx = test_ctx();
    let picture = edited_picture(&dir, &mut ctx);
    picture.keep_for_recovery(&dir, 1, "cat");
    picture.keep_for_recovery(&dir, 2, "");
    let mut next = Paint::new(None);
    next.rescue_dir = Some(dir.clone());
    next.offer_recovered();
    let texts: Vec<String> = (next.prompt.iter()).map(|(b, _)| b.fields.text.clone()).collect();
    let when = reprisefs::recovery::kept_at(&dir.join("recovery-2-.png"));
    assert_eq!(
        texts,
        [
            "The unsaved picture cat was recovered (1\u{a0}of\u{a0}2).\nDo you want to open it?"
                .to_string(),
            format!(
                "The unsaved picture Untitled ({when}) was recovered (2\u{a0}of\u{a0}2).\n\
                 Do you want to open it?"
            ),
        ]
    );
}

#[test]
fn save_as_offers_png_jpeg_jpeg_xl_and_bmp_in_that_order() {
    let types = repriseapp::saveas::types(75);
    let exts: Vec<&str> = types.iter().map(Still::extension).collect();
    assert_eq!(exts, ["png", "jpg", "jxl", "bmp"]);
    assert_eq!(types[1], Still::Jpg(75), "JPEG takes the quality row's");
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, how, _| Ok(format!("{how:?}").into_bytes().into());
    p.wait = std::time::Duration::ZERO;
    p.doc.dirty = true;
    p.saveas_dialog();
    p.saveas.as_mut().unwrap().0.set_filter(2);
    p.saveas_driven(Driven::Picked(dir.path().join("cat")));
    assert!(p.saving.is_some(), "a JPEG XL encodes on a worker");
    land_save(&mut p, &mut ctx);
    let jxl = dir.path().join("cat.jxl");
    assert_eq!(p.path.as_deref(), Some(jxl.as_path()));
    assert_eq!(
        std::fs::read(&jxl).unwrap(),
        format!("{:?}", types[2]).into_bytes(),
        "the worker's bytes, encoded at the JPEG XL settings"
    );
    assert!(p.saveas.is_none() && !p.doc.dirty);
}

/// Wakes `p` until its save lands; the reply of that wake.
fn land_save(p: &mut Paint, ctx: &mut Ctx) -> Reply {
    let mut reply = Reply::none();
    until("the save's end", || {
        reply = p.event(MAIN, Event::Wake, ctx);
        p.saving.is_none()
    });
    reply
}

#[test]
fn a_jxl_save_refuses_input_until_it_lands_then_acts_on_a_close_box_pressed_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, _, _| Ok(b"jxl".to_vec().into());
    p.wait = std::time::Duration::ZERO;
    pick(&mut p, &mut ctx, Tool::Pencil);
    drag(&mut p, &mut ctx, (1, 1), (6, 1), BTN_LEFT);
    let jxl = dir.path().join("cat.jxl");
    p.path = Some(jxl.clone());
    p.save();
    assert!(p.saving.is_some());
    let l = p.lay(&ctx);
    let (bar, _) = p.status(&l, &ctx).expect("the status bar");
    assert_eq!(bar.panels[0].text, "Saving the picture...");

    let before = p.doc.img.clone();
    drag(&mut p, &mut ctx, (1, 3), (6, 3), BTN_LEFT);
    assert_eq!(p.doc.img, before);
    assert!(!press_close(&mut p, &mut ctx).quit);

    let reply = land_save(&mut p, &mut ctx);
    assert_eq!(std::fs::read(&jxl).unwrap(), b"jxl");
    assert!(!p.doc.dirty);
    assert!(reply.quit);
}

#[test]
fn a_jxl_encoder_that_panics_fails_the_save_and_paint_takes_input_again() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, _, _| panic!("the codec broke");
    p.wait = std::time::Duration::ZERO;
    let jxl = dir.path().join("cat.jxl");
    p.path = Some(jxl.clone());
    pick(&mut p, &mut ctx, Tool::Pencil);
    let (x, y) = at(&p, &p.lay(&ctx), 3, 3);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    p.save();
    p.event(MAIN, release(x, y, BTN_LEFT), &mut ctx);
    let reply = land_save(&mut p, &mut ctx);
    assert!(!reply.quit);
    assert_eq!(
        prompt_text(&p),
        Some(format!(
            "Paint cannot save {}: The picture stopped encoding before it was done.",
            jxl.display()
        ))
    );
    assert!(p.doc.dirty && !jxl.exists());
    p.prompt.close();
    let before = p.doc.img.clone();
    drag(&mut p, &mut ctx, (1, 1), (6, 1), BTN_LEFT);
    assert_ne!(p.doc.img, before);
}

#[test]
fn a_save_into_a_folder_of_someone_else_names_the_missing_permission() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o555)).unwrap();
    let (mut p, mut ctx) = fresh();
    let to = dir.path().join("cat.png");
    p.path = Some(to.clone());
    p.event(MAIN, key(0x73, true), &mut ctx);
    let why = format!("you do not have permission to save in {}.", dir.path().display());
    let said = format!("Paint cannot save {}: {why}", to.display());
    assert_eq!(prompt_text(&p), Some(said));
}

#[test]
fn a_close_and_a_log_off_wait_until_the_box_of_a_failed_copy_of_an_unchanged_picture_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let refused: files::Encoder = |_, _, _| Err("the codec refused".into());
    let coded: files::Encoder = |_, _, _| Ok(b"new".to_vec().into());
    let held = |p: &Paint| p.unsaved.lock().unwrap().clone();
    for (encoder, name) in [
        (refused, "cat.jxl"),
        (refused, "cat.png"),
        (coded, "missing/cat.jxl"),
        (coded, "missing/cat.png"),
    ] {
        for (dialog, copy) in [(false, None), (true, None), (true, Some(Bitmap::new(2, 2, BLACK)))]
        {
            let mut p = Paint::new(None);
            p.encoder = encoder;
            p.wait = std::time::Duration::ZERO;
            let path = dir.path().join(name);
            if dialog {
                p.saveas_dialog();
                p.saveas.as_mut().unwrap().1 = copy;
                p.saveas_driven(Driven::Picked(path));
            } else {
                p.path = Some(path);
                p.save();
            }
            p.event(MAIN, Event::Focus(true), &mut ctx);
            let saving = "The picture is still being saved";
            assert_eq!(held(&p).as_deref(), Some(saving), "{name}");
            let cancel = p.prompt.win().expect("the save's box is up");
            assert!(repriseapp::reaches(&p, cancel, &key(0xff1b, false), &ctx));
            match dialog {
                true => assert!(!close_reaches(&p, &ctx), "Save As closes first"),
                false => assert!(!press_close(&mut p, &mut ctx).quit),
            }
            assert!(!land_save(&mut p, &mut ctx).quit, "{name}");
            let text = prompt_text(&p).expect("the box is up");
            assert!(text.starts_with("Paint cannot save "), "{text}");
            assert!(!close_reaches(&p, &ctx), "{name}: not before it is read");
            assert!(p.saveas.is_some() == dialog && !p.doc.dirty);
            let unread = "A message about saving the picture has not been read";
            assert_eq!(held(&p).as_deref(), Some(unread), "{name}");
            let win = p.prompt.win().unwrap();
            p.event(win, key(0xff0d, false), &mut ctx);
            assert_eq!(held(&p), None, "{name}");
        }
    }
}

#[test]
fn a_quoted_save_as_name_is_written_as_typed() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Paint::new(None);
    p.saveas_dialog();
    p.saveas.as_mut().unwrap().0.type_file_name("\"cat\"");
    let path = dir.path().join("cat");
    p.saveas_driven(Driven::Picked(path.clone()));
    assert!(path.exists());
    assert!(!dir.path().join("cat.png").exists());
    assert!(file::load(&path).is_ok(), "as a PNG");
}

/// One frame, 4x2.
fn write_gif(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    let frame = image::RgbaImage::from_pixel(4, 2, image::Rgba([200, 30, 30, 255]));
    image::codecs::gif::GifEncoder::new(&mut bytes).encode_frame(image::Frame::new(frame)).unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

/// Reads any HEIC as a picture of 3x2, or says its library is missing.
struct Heic {
    missing: bool,
}

impl repriseapp::decode::ImageDecoder for Heic {
    fn probe(&self, bytes: &[u8]) -> bool {
        repriseapp::decode::is_heic(bytes)
    }

    fn decode(
        &self,
        _: &[u8],
        _: (u32, u32),
        _: repriseapp::decode::Budget,
    ) -> Result<repriseapp::decode::Decoded, repriseapp::decode::Unread> {
        if self.missing {
            return Err(repriseapp::decode::Unread::NoDecoder);
        }
        Ok(repriseapp::decode::Decoded {
            canvas: Canvas::new(3, 2),
            width: 3,
            height: 2,
            profile: Default::default(),
        })
    }
}

#[test]
fn a_heic_opens_and_saves_under_a_new_name_and_one_without_its_library_names_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("IMG_2002.HEIC");
    let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
    std::fs::write(&path, heic).unwrap();
    let open = |missing: bool| {
        let mut decoders = repriseapp::decode::Decoders::built_in();
        decoders.register(Box::new(Heic { missing }));
        file::open_with(&decoders, &path)
    };
    let mut p = Paint::new(None);
    p.doc = open(false).unwrap().0;
    p.path = Some(path.clone());
    assert_eq!((p.doc.img.w, p.doc.img.h), (3, 2));
    p.save();
    let (dlg, _) = p.saveas.as_ref().expect("Save As opens");
    assert_eq!(dlg.file_name(), "IMG_2002.png");
    p.saveas_driven(Driven::Picked(dir.path().join("IMG_2002.png")));
    assert!(dir.path().join("IMG_2002.png").exists());
    assert_eq!(std::fs::read(&path).unwrap(), heic);
    let why = open(true).err().unwrap();
    assert!(why.contains("install the libde265 package"), "{why}");
}

#[test]
fn save_on_a_gif_opens_save_as_on_a_png_and_leaves_the_gif() {
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("party.gif");
    let bytes = write_gif(&gif);
    let mut p = Paint::new(Some(gif.clone()));
    assert_eq!(p.path.as_deref(), Some(gif.as_path()));
    p.save();
    assert_eq!(std::fs::read(&gif).unwrap(), bytes);
    let (dlg, _) = p.saveas.as_ref().expect("Save As opens");
    assert_eq!(dlg.file_name(), "party.png");
    assert_eq!(dlg.filter(), 0, "Save as type is PNG");
    assert!(p.after_save.is_none());

    p.saveas = None;
    p.set_background();
    assert_eq!(prompt_text(&p), Some(tr!("background-save-first")));
    assert!(p.saveas.is_none(), "no background can show a GIF");
    answer(&mut p, Some(0));
    assert!(p.saveas.is_some());
    assert_eq!(p.after_save, Some(Then::Background));

    p.saveas = None;
    p.doc.dirty = true;
    let reply = p.answered(Prompt::SaveChanges(Then::Quit), Some(0));
    assert!(!reply.quit, "nothing quits before Save As is done");
    assert_eq!(std::fs::read(&gif).unwrap(), bytes);
    assert!(p.saveas.is_some());
    assert_eq!(p.after_save, Some(Then::Quit));
}

#[test]
fn a_background_much_smaller_than_the_screen_asks_to_be_centered_or_enlarged() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.file("small.png", black_png());
    let mut p = Paint::new(Some(pic.clone()));
    p.config = dir.path().join("config.toml");
    let (w, h) = (p.doc.img.w, p.doc.img.h);
    let config = |p: &Paint| std::fs::read_to_string(&p.config).unwrap_or_default();

    p.screen = Some((2 * w, h));
    p.set_background();
    assert_eq!(prompt_text(&p), Some(repriseconf::wallpaper::small_text()));
    assert_eq!(config(&p), "");
    answer(&mut p, None);
    assert_eq!(config(&p), "", "Cancel sets nothing");
    p.answered(Prompt::SmallBackground(pic.clone()), Some(1));
    let filled = config(&p);
    assert!(filled.contains("small.png") && !filled.contains("position"));
    p.answered(Prompt::SmallBackground(pic.clone()), Some(0));
    assert!(config(&p).contains("position = \"center\""), "{}", config(&p));
    p.set_background();
    assert_eq!(prompt_text(&p), None, "a background that is centered asks nothing");

    std::fs::remove_file(&p.config).unwrap();
    p.screen = Some((2 * w - 1, 2 * h - 1));
    p.set_background();
    assert_eq!(prompt_text(&p), None, "nor one that grows less");
    assert!(config(&p).contains("small.png"));
}

#[test]
fn a_background_leaves_the_original_alone_until_a_yes() {
    let dir = tempfile::tempdir().unwrap();
    let photo = |name| {
        let path = dir.path().join(name);
        file::save(&Bitmap::new(40, 30, WHITE), &path, &Still::Jpg(60)).unwrap();
        let mut p = Paint::new(Some(path.clone()));
        p.config = dir.path().join(format!("{name}.toml"));
        (p, std::fs::read(&path).unwrap(), path)
    };
    let set = |p: &Paint| p.config.exists();

    let (mut p, original, path) = photo("scan.jpe");
    p.set_background();
    assert!(set(&p) && p.prompt.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), original);

    let (mut p, original, path) = photo("beach.jpg");
    p.doc.replace(Bitmap::new(4, 3, BLACK));
    p.screen = Some((60, 45));
    for (pick, sets) in [(None, false), (Some(1), true)] {
        p.set_background();
        assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::Background));
        answer(&mut p, pick);
        assert_eq!(prompt_text(&p), None, "the file is large enough");
        assert_eq!(set(&p), sets, "{pick:?}");
        assert_eq!(std::fs::read(&path).unwrap(), original, "{pick:?}");
        assert!(p.unsaved_now(), "{pick:?}");
    }
    p.screen = None;
    p.set_background();
    answer(&mut p, Some(0));
    assert_eq!(file::load(&path).unwrap().w, 4);
    assert!(!p.unsaved_now() && p.prompt.is_empty());
}

#[test]
fn save_as_starts_on_the_pictures_name_and_type() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("DSC_0001.jpg");
    file::save(&Bitmap::new(3, 3, WHITE), &photo, &Still::Jpg(90)).unwrap();
    let mut p = Paint::new(Some(photo));
    p.doc.dirty = true;
    p.saveas_dialog();
    let (dlg, _) = p.saveas.as_ref().expect("Save As opens");
    assert_eq!((dlg.file_name(), dlg.filter()), ("DSC_0001.jpg", 1));

    let card = dir.path().join("summer-card.jpg");
    p.saveas_driven(Driven::Picked(card.clone()));
    assert_eq!(p.path.as_deref(), Some(card.as_path()));
    p.saveas_dialog();
    let (dlg, _) = p.saveas.as_ref().expect("Save As opens again");
    assert_eq!((dlg.file_name(), dlg.filter()), ("summer-card.jpg", 1));

    let mut p = Paint::new(None);
    p.saveas_dialog();
    let (dlg, _) = p.saveas.as_ref().unwrap();
    assert_eq!((dlg.file_name(), dlg.filter()), ("Untitled.png", 0));
}

#[test]
fn copy_to_is_greyed_until_a_selection_and_writes_only_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = changed_picture(dir.path(), &mut ctx);
    let drawing = p.path.clone().unwrap();
    let enabled = |p: &Paint| {
        matches!(
            p.bar.menus[menu::title::EDIT][menu::row::COPY_TO],
            reprisekit::controls::menu::MenuItem::Entry { enabled: true, .. }
        )
    };
    assert!(!enabled(&p));
    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    assert!(p.saveas.is_none());

    p.doc.img.fill_rect(Rect::new(2, 2, 3, 2), 0xFF12_3456);
    let code = reprisefs::pngturn::chunk(*b"cICP", &[12, 13, 0, 1]).unwrap();
    let color = Embedded::Coded { chunks: code.into(), icc: Some(rgb_profile().into()) };
    p.doc.profile = color.clone();
    p.doc.exif = Some(reprisebus::testbus::oriented(1));
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (2, 2), (4, 3), BTN_LEFT);
    assert!(enabled(&p));
    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    let (dlg, _) = p.saveas.as_ref().expect("Copy To opens Save As");
    assert_eq!((dlg.title(), dlg.file_name()), ("Copy To", ""));
    assert_eq!(p.children(&ctx).last().unwrap().title, "Copy To");

    let part = dir.path().join("part.png");
    p.saveas_driven(Driven::Picked(dir.path().join("part")));
    assert!(p.saveas.is_none());
    let written = std::fs::read(&part).unwrap();
    assert_eq!(repriseapp::decode::profile(&written), color);
    assert_eq!(reprisefs::exif::tiff_of(&written), None, "nothing else of the picture's file");
    let copied = file::load(&part).unwrap();
    assert_eq!((copied.w, copied.h), (3, 2));
    assert!(copied.px.iter().all(|&c| c == 0xFF12_3456));
    assert_eq!(p.path.as_deref(), Some(drawing.as_path()));
    assert!(p.doc.dirty);
    assert!(p.doc.sel.is_some());

    file::save(&Bitmap::new(2, 2, WHITE), &drawing, &PNG).unwrap();
    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    p.saveas_driven(Driven::Picked(drawing.clone()));
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::Overwrite(drawing.clone(), PNG));
    answer(&mut p, Some(0));
    assert_eq!(file::load(&drawing).unwrap(), copied);
    assert!(p.saveas.is_none() && p.doc.dirty);
}

#[test]
fn a_jpeg_xl_copy_to_encodes_the_selection_on_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.encoder = |img, _, _| Ok(format!("{}x{}", img.w, img.h).into_bytes().into());
    p.wait = std::time::Duration::ZERO;
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (2, 2), (5, 3), BTN_LEFT);
    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    p.saveas.as_mut().unwrap().0.set_filter(2);
    p.saveas_driven(Driven::Picked(dir.path().join("part")));
    assert!(p.saving.is_some());
    land_save(&mut p, &mut ctx);
    assert_eq!(std::fs::read(dir.path().join("part.jxl")).unwrap(), b"4x2");
    assert!(p.path.is_none() && p.saveas.is_none());
}

#[test]
fn paste_from_floats_the_picked_picture_at_the_view_s_top_left() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("stamp.png");
    file::save(&Bitmap::new(3, 2, BLACK), &picked, &PNG).unwrap();
    let (mut p, mut ctx) = fresh();
    p.command(menu::title::EDIT, menu::row::PASTE_FROM, &ctx);
    let (dlg, _) = p.open.as_ref().expect("Paste From opens a file dialog");
    assert_eq!(dlg.title(), "Paste From");
    p.open_driven(Driven::Cancelled, &ctx);
    assert!(p.open.is_none() && p.doc.sel.is_none());

    p.command(menu::title::EDIT, menu::row::PASTE_FROM, &ctx);
    p.open_driven(Driven::Picked(picked.clone()), &ctx);
    assert!(p.open.is_none() && p.prompt.is_empty());
    assert!(p.path.is_none(), "the picture keeps its name");
    assert_eq!(p.tool, Tool::Select);
    let s = p.doc.sel.as_ref().expect("the picked picture is a selection");
    assert!(s.float.is_some());
    assert_eq!(s.rect, Rect::new(0, 0, 3, 2));
    p.event(MAIN, key(0xff0d, false), &mut ctx);
    assert_eq!(p.doc.img.get(2, 1), Some(BLACK), "Enter lays it down");

    p.command(menu::title::EDIT, menu::row::PASTE_FROM, &ctx);
    p.open_driven(Driven::Picked(dir.path().join("gone.png")), &ctx);
    assert!(prompt_text(&p).is_some_and(|t| t.contains("The file was not found.")));
    assert!(p.open.is_some());

    let junk = dir.file("junk.png", b"not a picture");
    let mut p = Paint::new(None);
    p.command(menu::title::EDIT, menu::row::PASTE_FROM, &ctx);
    p.open_driven(Driven::Picked(junk), &ctx);
    assert!(prompt_text(&p).is_some_and(|t| t.contains("not a picture Paint reads")));
    assert!(p.open.is_some() && p.doc.sel.is_none());
}

#[test]
fn copy_to_onto_the_unchanged_picture_s_own_file_marks_it_changed() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("photo.png");
    file::save(&Bitmap::new(6, 4, BLACK), &own, &PNG).unwrap();
    let xbel = dir.path().join("recently-used.xbel");
    let mut ctx = test_ctx();
    let mut p = Paint::new(Some(own.clone()));
    p.recent = Recent::at(DESKTOP, Some(xbel.clone()));
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (1, 1), (2, 2), BTN_LEFT);
    assert!(!p.doc.dirty);

    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    p.saveas_driven(Driven::Picked(dir.path().join("part.png")));
    assert!(!p.doc.dirty, "a copy elsewhere leaves the picture unchanged");
    p.recent.settle();
    assert!(!xbel.exists(), "Copy To records nothing in Recent Files");

    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    p.saveas_driven(Driven::Picked(own.clone()));
    answer(&mut p, Some(0));
    assert_eq!(file::load(&own).unwrap().w, 2);
    assert!(p.doc.dirty, "the picture on screen is no longer the file");
    assert_eq!(p.path.as_deref(), Some(own.as_path()));
}

#[test]
fn a_save_over_a_file_changed_on_disk_asks_first_and_the_next_one_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    file::save(&Bitmap::new(6, 4, WHITE), &path, &PNG).unwrap();
    let mut p = Paint::new(Some(path.clone()));
    let mut ctx = test_ctx();
    let draw = |p: &mut Paint, ctx: &mut Ctx, colour| {
        p.doc.img.set(1, 1, colour);
        p.doc.dirty = true;
        p.event(MAIN, key(0x73, true), ctx)
    };
    let ask = "photo.png has changed on disk since you opened it.\nSave anyway?";
    std::fs::write(&path, "theirs").unwrap();

    draw(&mut p, &mut ctx, BLACK);
    assert_eq!(prompt_text(&p).as_deref(), Some(ask));
    let (b, _) = p.prompt.up().unwrap();
    assert_eq!((b.fields.buttons.len(), b.fields.default), (2, 1), "No");
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    answer(&mut p, Some(1));
    assert!(p.doc.dirty);

    p.save();
    std::fs::write(&path, "theirs again").unwrap();
    answer(&mut p, Some(0));
    assert_eq!(prompt_text(&p).as_deref(), Some(ask), "it changed again under the box");
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs again");
    answer(&mut p, Some(0));
    assert_eq!(file::load(&path).unwrap(), p.doc.img);
    assert!(!p.doc.dirty);

    draw(&mut p, &mut ctx, WHITE);
    assert!(p.prompt.is_empty(), "the file is as Paint wrote it");
    assert_eq!(file::load(&path).unwrap(), p.doc.img);
}

#[test]
fn no_over_a_file_changed_on_disk_drops_the_quit_and_the_open_waiting_on_the_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    file::save(&Bitmap::new(6, 4, WHITE), &path, &PNG).unwrap();
    let mut p = Paint::new(Some(path.clone()));
    std::fs::write(&path, "theirs").unwrap();
    p.doc.dirty = true;
    assert!(!p.confirm(Then::Quit).quit);
    assert!(!answer(&mut p, Some(0)).quit);
    assert!(!answer(&mut p, None).quit);

    p.saveas_dialog();
    p.after_save = Some(Then::Open);
    p.saveas_driven(Driven::Picked(path.clone()));
    answer(&mut p, Some(1));
    assert!(p.after_save.is_none() && p.doc.dirty);
    assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
}

#[test]
fn a_copy_to_onto_the_pictures_own_file_is_no_change_from_outside() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    file::save(&Bitmap::new(6, 4, WHITE), &path, &PNG).unwrap();
    let mut p = Paint::new(Some(path.clone()));
    p.saveas_dialog();
    p.saveas.as_mut().unwrap().1 = Some(Bitmap::new(2, 2, BLACK));
    p.saveas_driven(Driven::Picked(path.clone()));
    answer(&mut p, Some(0));
    assert_eq!(file::load(&path).unwrap().w, 2);
    p.save();
    assert!(p.prompt.is_empty());
    assert_eq!(file::load(&path).unwrap().w, 6);
}

#[test]
fn yes_over_a_file_changed_on_disk_saves_a_paste_that_landed_under_the_box() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    file::save(&Bitmap::new(6, 4, WHITE), &path, &PNG).unwrap();
    let mut p = Paint::new(Some(path.clone()));
    std::fs::write(&path, "theirs").unwrap();
    p.doc.dirty = true;
    p.save();
    p.event(MAIN, Event::PastedImage(black_png()), &mut test_ctx());
    answer(&mut p, Some(0));
    assert!(p.doc.sel.is_none() && !p.doc.dirty);
    let saved = file::load(&path).unwrap();
    assert_eq!(saved.px[..3], [BLACK, BLACK, WHITE]);
}

#[test]
fn a_file_changed_while_its_jxl_encodes_asks_and_yes_acts_on_the_close_pressed_meanwhile() {
    static OTHER: Mutex<Option<PathBuf>> = Mutex::new(None);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.file("dunes.jxl", "old");
    let (mut p, mut ctx) = fresh();
    p.path = Some(path.clone());
    p.stamp = Stamp::of(&path);
    p.doc.dirty = true;
    p.wait = std::time::Duration::ZERO;
    p.encoder = |_, _, _| {
        if let Some(path) = OTHER.lock().unwrap().take() {
            std::fs::write(path, "theirs").unwrap();
        }
        Ok(b"ours".to_vec().into())
    };
    for pick in [1, 0] {
        *OTHER.lock().unwrap() = Some(path.clone());
        p.save();
        p.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!land_save(&mut p, &mut ctx).quit);
        assert_eq!(p.prompt.len(), 1, "no Save changes behind the question");
        assert!(matches!(prompt_up(&p), Some((Prompt::Changed(..), _))));
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert!(!answer(&mut p, Some(pick)).quit && p.doc.dirty);
        p.stamp = Stamp::of(&path);
    }
    assert!(land_save(&mut p, &mut ctx).quit);
    assert_eq!(std::fs::read(&path).unwrap(), b"ours");
}

/// Closes the box that is up with button `pick` and acts on it.
pub(crate) fn answer(p: &mut Paint, pick: Option<usize>) -> Reply {
    let (what, _) = prompt_up(p).expect("a box is up");
    p.prompt.close();
    p.answered(what, pick)
}

#[test]
fn a_copy_to_that_cannot_write_keeps_save_as_up_and_the_picture_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (1, 1), (2, 2), BTN_LEFT);
    p.command(menu::title::EDIT, menu::row::COPY_TO, &ctx);
    p.saveas_driven(Driven::Picked(dir.path().join("missing").join("part.png")));
    assert!(prompt_text(&p).is_some());
    assert!(matches!(p.saveas, Some((_, Some(_)))));
    assert!(p.path.is_none() && !p.doc.dirty);
}

/// 2x1, as the clipboard gives it.
fn black_png() -> Vec<u8> {
    file::encode(&Bitmap::new(2, 1, BLACK), &PNG, None).unwrap().bytes
}

#[test]
fn a_picture_pasted_under_open_asks_to_save_before_the_pick_replaces_it() {
    // A paste lands whenever the clipboard's owner writes it, so also under a box.
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, WHITE), &picked, &PNG).unwrap();
    let (mut p, mut ctx) = fresh();
    p.command(menu::title::FILE, menu::row::OPEN, &ctx);
    assert!(p.open.is_some());
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);

    p.open_driven(Driven::Picked(picked.clone()), &ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(BLACK), "the pick leaves the paste");
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::Pick(picked.clone())));
    assert!(p.open.is_none());

    answer(&mut p, Some(1));
    assert_eq!(p.path.as_deref(), Some(picked.as_path()), "No opens the pick");
    assert_eq!((p.doc.img.w, p.doc.img.h), (3, 3));
}

#[test]
fn no_on_save_changes_lets_go_of_a_picture_pasted_under_it() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, WHITE), &picked, &PNG).unwrap();
    let mut ctx = test_ctx();
    let mut p = changed_picture(dir.path(), &mut ctx);
    p.command(menu::title::FILE, menu::row::OPEN, &ctx);
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    answer(&mut p, Some(1));

    p.open_driven(Driven::Picked(picked.clone()), &ctx);
    assert!(prompt_up(&p).is_none(), "No was the answer for the paste too");
    assert_eq!(p.path.as_deref(), Some(picked.as_path()));
}

/// After No on the Save changes that Open asked; the path is the recovery file.
fn no_then_open(dir: &Path, ctx: &mut Ctx) -> (Paint, PathBuf) {
    let kept = dir.file("kept.png", black_png());
    let mut p = changed_picture(dir, ctx);
    p.rescued = Some(kept.clone());
    p.command(menu::title::FILE, menu::row::OPEN, ctx);
    answer(&mut p, Some(1));
    assert!(p.open.is_some(), "No brings Open up");
    (p, kept)
}

fn kept_unsaved(p: &Paint, kept: &Path) {
    assert!(p.doc.dirty, "the picture stays unsaved");
    assert_eq!(p.rescued.as_deref(), Some(kept));
    assert!(kept.exists(), "its recovery file stays");
}

#[test]
fn cancel_in_open_after_no_keeps_the_picture_unsaved_and_a_close_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let (mut p, kept) = no_then_open(dir.path(), &mut ctx);
    p.open_driven(Driven::Cancelled, &ctx);
    assert!(p.open.is_none());
    kept_unsaved(&p, &kept);
    let reply = p.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(!reply.quit);
    assert_eq!(prompt_up(&p).map(|(what, _)| what), Some(Prompt::SaveChanges(Then::Quit)));
}

#[test]
fn a_pick_after_no_that_fails_to_load_keeps_the_picture_and_the_next_pick_asks_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.file("bad.png", "not a picture");
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, WHITE), &picked, &PNG).unwrap();
    let mut ctx = test_ctx();
    let (mut p, kept) = no_then_open(dir.path(), &mut ctx);
    p.open_driven(Driven::Picked(bad), &ctx);
    assert!(prompt_text(&p).is_some());
    assert!(p.open.is_some());
    kept_unsaved(&p, &kept);

    p.prompt.close();
    p.open_driven(Driven::Picked(picked.clone()), &ctx);
    assert!(prompt_up(&p).is_none(), "the No still stands");
    assert_eq!(p.path.as_deref(), Some(picked.as_path()));
    assert!(!p.doc.dirty);
    assert!(p.rescued.is_none() && !kept.exists());
}

#[test]
fn a_paste_after_no_asks_again_before_the_pick_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, WHITE), &picked, &PNG).unwrap();
    let mut ctx = test_ctx();
    let (mut p, kept) = no_then_open(dir.path(), &mut ctx);
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    p.open_driven(Driven::Picked(picked.clone()), &ctx);
    assert_eq!(prompt_up(&p).map(|(what, _)| what), Some(Prompt::SaveChanges(Then::Pick(picked))));
    kept_unsaved(&p, &kept);
}

#[test]
fn opening_the_recovery_file_after_no_shows_it_as_the_unsaved_picture_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("kept.png", dir.path().join("link.png")).unwrap();
    let mut ctx = test_ctx();
    for name in ["kept.png", "link.png"] {
        let (mut p, kept) = no_then_open(dir.path(), &mut ctx);
        p.open_driven(Driven::Picked(dir.path().join(name)), &ctx);
        assert!(p.open.is_none());
        assert_eq!(p.path, None, "{name} opens as Untitled");
        assert_eq!(p.doc.img.get(0, 0), Some(BLACK));
        kept_unsaved(&p, &kept);
    }
}

#[test]
fn no_on_a_pick_after_a_paste_under_open_that_fails_to_load_keeps_the_paste_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.file("bad.png", "not a picture");
    let kept = dir.file("kept.png", black_png());
    let (mut p, mut ctx) = fresh();
    p.rescued = Some(kept.clone());
    p.command(menu::title::FILE, menu::row::OPEN, &ctx);
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    p.open_driven(Driven::Picked(bad.clone()), &ctx);
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::Pick(bad)));
    answer(&mut p, Some(1));
    assert!(p.open.is_none());
    assert!(prompt_text(&p).is_some());
    p.prompt.close();
    assert_eq!(p.discarding, None, "the No ends with Open down");
    kept_unsaved(&p, &kept);
    let reply = p.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(!reply.quit);
    assert_eq!(prompt_up(&p).map(|(what, _)| what), Some(Prompt::SaveChanges(Then::Quit)));
}

#[test]
fn an_open_that_does_not_end_shows_a_box_and_cancel_keeps_the_picture_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, BLACK), &picked, &PNG).unwrap();
    let mut ctx = test_ctx();
    type Ask<'a> = &'a dyn Fn(&mut Paint, &Ctx);
    let asks: [(&str, Ask); 4] = [
        ("open", &|p, ctx| {
            p.open_driven(Driven::Picked(picked.clone()), ctx);
        }),
        ("paste", &|p, ctx| {
            p.paste_picked(&picked, ctx);
        }),
        ("recovered", &|p, _| {
            p.recovered_answered(picked.clone(), Some(0));
        }),
        ("out of a web page", &|p, ctx| {
            p.confined = Arc::new(Decoders::built_in());
            p.paste_dropped("picked.png", std::fs::read(&picked).unwrap().into(), ctx);
        }),
    ];
    for (how, ask) in asks {
        let (mut p, kept) = no_then_open(dir.path(), &mut ctx);
        p.wait = std::time::Duration::ZERO;
        let before = (p.doc.img.clone(), p.path.clone());
        ask(&mut p, &ctx);
        assert_eq!(prompt_text(&p).as_deref(), Some("Opening picked.png..."));
        p.event(MAIN, key(0x69, true), &mut ctx);
        assert!(!p.fx.applying, "{how}: no keys meanwhile");
        let win = p.prompt.win().unwrap();
        p.event(win, key(0xff1b, false), &mut ctx);
        assert!(p.loading.is_none() && p.prompt.is_empty(), "{how}");
        assert_eq!((p.doc.img.clone(), p.path.clone()), before, "{how}");
        kept_unsaved(&p, &kept);

        ask(&mut p, &ctx);
        until(how, || {
            p.event(MAIN, Event::Wake, &mut ctx);
            p.loading.is_none()
        });
        assert!(p.prompt.is_empty(), "{how}");
        let landed = match &p.doc.sel {
            Some(sel) => (sel.rect.width, sel.rect.height),
            None => (p.doc.img.w, p.doc.img.h),
        };
        assert_eq!(landed, (3, 3), "{how}");
    }
}

#[test]
fn a_close_lets_go_of_an_open_that_does_not_end() {
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked.png");
    file::save(&Bitmap::new(3, 3, BLACK), &picked, &PNG).unwrap();
    for dialog in [false, true] {
        let mut p = Paint::new(None);
        p.wait = std::time::Duration::ZERO;
        if dialog {
            p.open_dialog_files();
            assert!(!close_reaches(&p, &test_ctx()), "Open closes first");
        }
        p.open_picked(picked.clone());
        assert!(p.loading.is_some());
        let cancel = p.prompt.win().expect("the open's box is up");
        assert!(repriseapp::reaches(&p, cancel, &key(0xff1b, false), &test_ctx()));
        assert!(press_close(&mut p, &mut test_ctx()).quit);
    }
}

#[test]
fn a_picture_pasted_under_save_as_is_in_the_file_saved_before_quitting() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Pencil);
    drag(&mut p, &mut ctx, (1, 1), (6, 1), BTN_LEFT);
    p.event(MAIN, Event::CloseRequest, &mut ctx);
    answer(&mut p, Some(0));
    assert!(p.saveas.is_some(), "Yes on an untitled picture opens Save As");
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);

    let path = dir.path().join("drawing.png");
    assert!(p.saveas_driven(Driven::Picked(path.clone())).quit);
    let saved = file::load(&path).unwrap();
    assert_eq!(saved.get(0, 0), Some(BLACK), "the paste is saved");
    assert_eq!(saved.get(3, 1), Some(BLACK), "with the stroke");
}

#[test]
fn a_picture_pasted_under_flip_and_rotate_is_flipped_with_the_rest() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(10, 4, WHITE);
    p.open_dialog(dialogs::Kind::Flip);
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.dialog.is_none());
    assert_eq!(p.doc.img.get(9, 0), Some(BLACK), "the paste is flipped");
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE));
}

#[test]
fn delete_with_ctrl_or_alt_held_clears_no_selection() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    p.command(menu::title::EDIT, menu::row::SELECT_ALL, &ctx);
    for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
        for shift in [false, true] {
            let k = Event::Key(KeyInput {
                sym: keysym::DELETE,
                utf8: None,
                mods: Mods { ctrl, shift, alt },
                edit: None,
            });
            p.event(MAIN, k, &mut ctx);
            assert!(p.doc.sel.is_some(), "{ctrl} {shift} {alt}");
        }
    }
    p.event(MAIN, key(keysym::DELETE, false), &mut ctx);
    assert!(p.doc.sel.is_none());
}

#[test]
fn the_status_bar_shows_the_pointer_and_the_selection_size() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Select);
    let l = p.lay(&ctx);
    assert_eq!(p.status(&l, &ctx).unwrap().0.panels.len(), 3, "hint, position and zoom");
    drag(&mut p, &mut ctx, (5, 6), (14, 9), BTN_LEFT);
    let (bar, _) = p.status(&l, &ctx).unwrap();
    assert_eq!(bar.panels[1].text, "14,9");
    assert_eq!(bar.panels[2].text, "10x4");

    p.doc.img = Bitmap::new(1920, 1080, WHITE);
    p.command(menu::title::EDIT, menu::row::SELECT_ALL, &ctx);
    p.hover = Some((1024, 768));
    let (bar, _) = p.status(&l, &ctx).unwrap();
    assert_eq!(bar.panels[1].text, "1024,768");
    assert_eq!(bar.panels[2].text, "1920x1080");
}

#[test]
fn the_status_bars_zoom_slider_shows_and_sets_the_zoom() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(200, 120, WHITE);
    let slider = |p: &Paint, ctx: &Ctx| {
        let l = p.lay(ctx);
        let (bar, r) = p.status(&l, ctx).unwrap();
        let lay = statusbar::slider_layout(&bar, r, ctx.theme.text).expect("the slider fits");
        (bar.panels.last().unwrap().text.clone(), lay)
    };
    let (zoom, lay) = slider(&p, &ctx);
    assert_eq!(zoom, "100%");
    let (x, y) = (lay.thumb.right() + 4, lay.thumb.y + lay.thumb.height / 2);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    p.event(MAIN, release(x, y, BTN_LEFT), &mut ctx);
    assert_eq!(p.zoom, Zoom::times(2), "a click right of the thumb steps once");
    let (zoom, lay) = slider(&p, &ctx);
    assert_eq!(zoom, "200%");
    let (tx, ty) = (lay.thumb.x + lay.thumb.width / 2, lay.thumb.y + 4);
    p.event(MAIN, press(tx, ty, BTN_LEFT), &mut ctx);
    assert_eq!(p.zoom_thumb, Interaction::Pressed);
    p.event(MAIN, motion(lay.ticks[7], ty), &mut ctx);
    assert_eq!(p.zoom, view::ZOOMS[7]);
    p.event(MAIN, motion(lay.ticks[9] + 40, ty), &mut ctx);
    p.event(MAIN, release(lay.ticks[9] + 40, ty, BTN_LEFT), &mut ctx);
    assert_eq!((p.zoom, p.zoom_thumb), (Zoom::times(8), Interaction::Idle));
    assert_eq!(slider(&p, &ctx).0, "800%");
    let (bar, _) = p.status(&p.lay(&ctx), &ctx).unwrap();
    let read = bar.slider.map(|s| (s.value, s.values[s.track.pos]));
    assert_eq!(read, Some(("800%".into(), 800)), "a reader hears the zoom");
}

#[test]
fn a_narrow_status_bar_drops_the_zoom_slider() {
    let mut ctx = test_ctx();
    ctx.size = view::MIN_SIZE;
    let p = Paint::new(None);
    let l = p.lay(&ctx);
    let (bar, r) = p.status(&l, &ctx).unwrap();
    assert_eq!(statusbar::slider_layout(&bar, r, ctx.theme.text), None);
}

#[test]
fn at_text_150_the_first_window_and_the_status_fields_grow() {
    let (mut p, mut ctx) = fresh();
    ctx.text_size = 150;
    ctx.theme = Theme::default().with_form_text(150);
    assert_eq!(p.initial_size(&ctx), (989, 742), "17 px text over 11 px");
    ctx.size = p.initial_size(&ctx);
    p.doc.sel = Some(doc::Selection { rect: Rect::new(0, 0, 10, 10), mask: None, float: None });
    let l = p.lay(&ctx);
    let (bar, r) = p.status(&l, &ctx).unwrap();
    let panes = reprisekit::controls::statusbar::layout(&bar, r, ctx.theme.text);
    assert_eq!((panes[1].width, panes[2].width), (148, 148));
}

/// The tools whose hints fit beside a size.
const SIZED: [Tool; 9] = [
    Tool::FreeSelect,
    Tool::Select,
    Tool::Text,
    Tool::Line,
    Tool::Curve,
    Tool::Rect,
    Tool::Polygon,
    Tool::Ellipse,
    Tool::RoundRect,
];

#[test]
fn every_tool_hint_fits_the_first_window_at_each_text_size_and_beside_a_size() {
    reprisekit::pins::fonts();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 125, 150] {
            let theme = reprisekit::interfaces::theme_for(look).with_form_text(pct);
            let mut ctx = test_ctx();
            ctx.text = Rc::new(TextRenderer::load(&theme.fonts));
            let mut p = Paint::new(None);
            ctx.text_size = pct;
            ctx.theme = theme;
            ctx.size = p.initial_size(&ctx);
            let px = ctx.theme.fonts.size_px;
            for tool in doc::TOOLS {
                p.tool = tool;
                for sized in [false, true] {
                    if sized && !SIZED.contains(&tool) {
                        continue;
                    }
                    p.doc.sel = sized.then(|| doc::Selection {
                        rect: Rect::new(0, 0, 1024, 768),
                        mask: None,
                        float: None,
                    });
                    let (bar, r) = p.status(&p.lay(&ctx), &ctx).unwrap();
                    assert_eq!(bar.panels.len(), 3 + usize::from(sized));
                    let pane = statusbar::layout(&bar, r, ctx.theme.text)[0];
                    let hint = &bar.panels[0].text;
                    let need = ctx.text.measure(hint, false, px) + 2 * statusbar::TEXT_PAD + 2;
                    assert!(
                        need <= pane.width,
                        "{look:?} at {pct}%, sized {sized}: {hint:?} needs {need} px in a {} px \
                         pane",
                        pane.width
                    );
                }
            }
        }
    }
}

#[test]
fn the_window_is_pinned_in_each_interface_at_scale_one_and_two() {
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let mut ctx = test_ctx();
            ctx.size = (480, 360);
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut p = Paint::new(None);
            p.doc.img = Bitmap::new(200, 120, WHITE);
            pick(&mut p, &mut ctx, Tool::Rect);
            p.doc.opts.fill = doc::FillStyle::Both;
            p.doc.secondary = 0xFFFF_FF00;
            drag(&mut p, &mut ctx, (10, 10), (60, 40), BTN_LEFT);
            pick(&mut p, &mut ctx, Tool::Brush);
            drag(&mut p, &mut ctx, (80, 20), (150, 90), BTN_LEFT);
            let mut c = Canvas::with_scale(480, 360, s);
            ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
            if std::env::var_os("REPRISE_PAINT_PREVIEW").is_some() {
                reprisekit::raster::write_preview(&c, &format!("paint-{look:?}-{s}"));
            }
            got.push((format!("{look:?} {s}"), fnv(&c)));
        }
    }
    reprisekit::check_pins!("window", &got);
}

#[test]
fn a_transparent_png_keeps_its_clear_pixels_through_drawing_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("logo.png");
    let mut pic = Bitmap::new(20, 10, TRANSPARENT);
    pic.fill_rect(Rect::new(0, 0, 5, 10), 0x8000_00FF);
    file::save(&pic, &path, &PNG).unwrap();
    let mut ctx = test_ctx();
    let mut p = Paint::new(Some(path.clone()));
    assert_eq!(p.doc.img, pic, "opening keeps the alpha");

    pick(&mut p, &mut ctx, Tool::Pencil);
    drag(&mut p, &mut ctx, (10, 2), (14, 2), BTN_LEFT);
    assert_eq!(p.doc.img.get(12, 2), Some(p.doc.primary));
    assert_eq!(p.doc.primary >> 24, 0xFF, "the pencil paints opaque");
    pick(&mut p, &mut ctx, Tool::Picker);
    drag(&mut p, &mut ctx, (17, 7), (17, 7), BTN_LEFT);
    assert_eq!(p.doc.primary, WHITE, "a clear pixel picks as opaque white");

    p.save();
    let back = file::load(&path).unwrap();
    assert_eq!(back.get(0, 0), Some(0x8000_00FF));
    assert_eq!(back.get(19, 9), Some(TRANSPARENT));
    assert_eq!(back.get(12, 2), Some(BLACK));
}

#[test]
fn printing_draws_clear_pixels_on_white() {
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(2, 1, TRANSPARENT);
    p.doc.img.set(0, 0, BLACK);
    let (repriseapp::print::Doc::Picture { picture, .. }, _) = p.print_doc() else {
        panic!("Paint prints a picture");
    };
    assert_eq!(picture.pixels, [BLACK, WHITE]);
}

#[test]
fn printing_lays_a_floating_paste_and_a_moved_selection_where_they_show() {
    let printed = |p: &Paint| {
        let (repriseapp::print::Doc::Picture { picture, .. }, _) = p.print_doc() else {
            panic!("Paint prints a picture");
        };
        assert!(p.doc.sel.as_ref().is_some_and(|s| s.float.is_some()));
        picture
    };
    let black = |c: &Canvas| -> Vec<usize> {
        let on = |(i, &px): (usize, &u32)| (px == BLACK).then_some(i);
        c.pixels.iter().enumerate().filter_map(on).collect()
    };
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(8, 2, WHITE);
    p.doc.paste(Bitmap::new(2, 2, BLACK), (0, 0));
    assert_eq!(black(&printed(&p)), [0, 1, 8, 9]);

    let mut ctx = test_ctx();
    p.doc.finish();
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (0, 0), (1, 1), BTN_LEFT);
    drag(&mut p, &mut ctx, (0, 0), (5, 0), BTN_LEFT);
    assert_eq!(black(&printed(&p)), [5, 6, 13, 14]);
}

#[test]
fn the_clipboard_keeps_a_selection_s_alpha_both_ways() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(3, 2, TRANSPARENT);
    p.doc.img.set(0, 0, 0x8000_00FF);
    pick(&mut p, &mut ctx, Tool::Select);
    drag(&mut p, &mut ctx, (0, 0), (2, 1), BTN_LEFT);
    let png = p.event(MAIN, key(0x63, true), &mut ctx).copy_image.unwrap();
    let copied = file::decode(&png).unwrap();
    assert_eq!(copied.px[..3], [0x8000_00FF, TRANSPARENT, TRANSPARENT]);
    assert_eq!((copied.w, copied.h), (3, 2));

    let mut p = Paint::new(None);
    p.event(MAIN, Event::PastedImage(png.to_vec()), &mut ctx);
    let s = p.doc.sel.as_ref().expect("the paste floats");
    assert_eq!(s.float.as_ref(), Some(&copied));
}

#[test]
fn a_pasted_logo_with_soft_edges_saves_as_jpeg_without_a_light_ring() {
    let dir = tempfile::tempdir().unwrap();
    let mut logo = Bitmap::new(24, 24, TRANSPARENT);
    logo.fill_rect(Rect::new(4, 4, 16, 16), 0x8000_00FF);
    logo.fill_rect(Rect::new(8, 8, 8, 8), 0xFF00_00FF);
    let png = file::encode(&logo, &PNG, None).unwrap().bytes;
    for opaque in [true, false] {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(32, 32, BLACK);
        p.doc.opts.opaque = opaque;
        p.event(MAIN, Event::PastedImage(png.clone()), &mut ctx);
        p.event(MAIN, key(0xff0d, false), &mut ctx);
        assert!(p.doc.img.opaque(), "opaque {opaque}: no hole");
        let path = dir.path().join(format!("photo-{opaque}.jpg"));
        p.path = Some(path.clone());
        p.save();
        let back = file::load(&path).unwrap();
        let ring = back.get(6, 12).unwrap();
        let (r, g, b) = ((ring >> 16) & 0xFF, (ring >> 8) & 0xFF, ring & 0xFF);
        assert!(r < 48 && g < 48 && b > 96, "opaque {opaque}: half blue on black, got {ring:08X}");
    }
}

#[test]
fn clear_pixels_show_over_a_checkerboard_pinned_at_scale_one_and_two() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for s in [1, 2] {
        let draw = |pic: Bitmap| {
            let mut ctx = test_ctx();
            ctx.size = (240, 200);
            let mut p = Paint::new(None);
            p.doc.img = pic;
            let mut c = Canvas::with_scale(240, 200, s);
            ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
            c
        };
        let mut pic = Bitmap::new(40, 24, TRANSPARENT);
        pic.fill_rect(Rect::new(0, 0, 10, 24), 0xFFFF_0000);
        pic.fill_rect(Rect::new(10, 0, 30, 4), 0x8000_0000);
        let c = draw(pic);
        let count = |c: &Canvas, v: u32| c.pixels.iter().filter(|&&p| p == v).count();
        let opaque = draw(Bitmap::new(40, 24, WHITE));
        let s2 = (s * s) as usize;
        assert_eq!(
            count(&c, 0xFFFF_0000) - count(&opaque, 0xFFFF_0000),
            240,
            "opaque pixels show as they are, one device px each"
        );
        assert!(
            count(&c, view::CHECK[1]) >= count(&opaque, view::CHECK[1]) + 8 * 8 * s2,
            "clear pixels show the checkerboard's grey cells"
        );
        got.push((format!("scale {s}"), fnv(&c)));
    }
    reprisekit::check_pins!("checkerboard", &got);
}

fn typed(p: &mut Paint, ctx: &mut Ctx, s: &str) {
    for ch in s.chars() {
        p.event(MAIN, letter(ch), ctx);
    }
}

#[test]
fn the_text_caret_inverts_the_picture_so_a_stem_under_it_shows_white() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(160, 100, WHITE);
    p.doc.img.fill_rect(Rect::new(10, 10, 1, 4), BLACK);
    p.doc.primary = 0xFFFF_0000;
    p.doc.opts.opaque = false;
    pick(&mut p, &mut ctx, Tool::Text);
    p.text.font = textbox::Font { family: "Tahoma".into(), px: 13, ..textbox::Font::default() };
    drag(&mut p, &mut ctx, (10, 10), (90, 25), BTN_LEFT);
    let fit = p.text.fit(p.doc.text_box.unwrap());
    assert_eq!(fit.x, 10, "the box starts on the stem");
    let k = p.text.caret(fit.width);
    assert_eq!((k.x, k.y), (0, 0), "an empty box has its caret at 0");
    let (off, on) = (p.shown(fit, false), p.shown(fit, true));
    for y in 0..fit.height {
        for x in 0..fit.width {
            let was = off.get(x, y).unwrap();
            let want = if x == 0 && y < k.height { was ^ 0x00FF_FFFF } else { was };
            assert_eq!(on.get(x, y), Some(want), "({x}, {y})");
        }
    }
    assert_eq!(off.get(0, 0), Some(BLACK), "the stem shows through the box");
    assert_eq!(on.get(0, 0), Some(WHITE), "and shows white under the caret");
    let foot = k.height - 1;
    assert_eq!(off.get(0, foot), Some(WHITE));
    assert_eq!(
        on.get(0, foot),
        Some(BLACK),
        "below the stem the caret is black, not the primary colour"
    );
}

/// "Hi" typed on a 400x300 picture.
fn typing(ctx: &mut Ctx, zoom: Zoom) -> Paint {
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(400, 300, WHITE);
    pick(&mut p, ctx, Tool::Text);
    drag(&mut p, ctx, (10, 10), (60, 40), BTN_LEFT);
    typed(&mut p, ctx, "Hi");
    p.zoom_to(zoom, Some((0, 0)), ctx);
    p
}

/// Where the window reports a caret that blinks.
fn caret_of(p: &mut Paint, ctx: &Ctx) -> Option<Rect> {
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    p.draw(MAIN, &mut c, ctx);
    c.take_caret()
}

#[test]
fn the_text_boxs_caret_blinks_alone_at_every_zoom() {
    reprisekit::pins::fonts();
    for mut ctx in [test_ctx(), glass_ctx((1000, 600))] {
        for zoom in [Zoom::over(2), view::ACTUAL, Zoom::times(4)] {
            let mut p = typing(&mut ctx, zoom);
            let (whole, blink) = repriseapp::check_blink_for_tests(&mut p, MAIN, &mut ctx);
            assert!(blink * 50 < whole, "{zoom:?}: {blink} of {whole} px");
        }
    }
}

#[test]
fn a_text_caret_out_of_view_blinks_in_one_px_and_keeps_the_candidates_in_view() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = typing(&mut ctx, Zoom::times(8));
    assert!(caret_of(&mut p, &ctx).is_some_and(|r| r.height > 1));
    let shown = composing(&mut p, &ctx, "", 0).take_spot().expect("a spot");
    p.scroll.down.top = 1500;
    p.hold_scroll(&ctx);
    let v = p.lay(&ctx).view;
    let one = Rect::new(v.x, v.y, 1, 1);
    assert_eq!(caret_of(&mut p, &ctx), Some(one), "scrolled away");
    let away = composing(&mut p, &ctx, "", 0).take_spot().expect("a spot");
    assert_eq!(away.caret.intersect(&v), away.caret, "{away:?}");
    assert_eq!(away.field, shown.field, "scrolling ends no composing");
    p.scroll.down.top = 0;
    p.commit_text();
    assert_eq!(caret_of(&mut p, &ctx), None, "no text box");
    assert_eq!(composing(&mut p, &ctx, "", 0).take_spot(), None);
}

/// Holds the edit key it stands for, as the host sends it.
fn ctrl(sym: u32, shift: bool) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Mods { ctrl: true, shift, ..Mods::default() },
        edit: reprisekit::textedit::key_for(sym, true, shift, None),
    })
}

fn inked(img: &Bitmap) -> usize {
    img.px.iter().filter(|&&px| px != WHITE).count()
}

#[test]
fn ctrl_s_saves_the_picture_with_the_text_in_the_open_box() {
    reprisekit::pins::fonts();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("note.png");
    file::save(&Bitmap::new(200, 100, WHITE), &path, &PNG).unwrap();
    let mut ctx = test_ctx();
    let mut p = Paint::new(Some(path.clone()));
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (90, 40), BTN_LEFT);
    typed(&mut p, &mut ctx, "Hi");
    p.event(MAIN, ctrl(0x73, false), &mut ctx);
    assert!(inked(&file::load(&path).unwrap()) > 20);
    assert!(p.doc.text_box.is_none());
    assert!(!p.unsaved_now());
}

#[test]
fn the_programs_shortcuts_act_with_a_text_box_open() {
    reprisekit::pins::fonts();
    type Acted = fn(&Paint) -> bool;
    let asks: Acted = |p| p.prompt.iter().count() == 1;
    let cases: [(&str, u32, bool, bool, Acted); 14] = [
        ("Ctrl+N", 0x6e, false, false, asks),
        ("Ctrl+O", 0x6f, false, false, asks),
        ("Ctrl+Shift+S", 0x53, true, false, |p| p.saveas.is_some()),
        ("Ctrl+P", 0x70, false, false, |p| !p.printing.idle()),
        ("Ctrl+R", 0x72, false, false, |p| matches!(p.dialog, Some((Kind::Flip, _)))),
        ("Ctrl+W", 0x77, false, false, |p| matches!(p.dialog, Some((Kind::Stretch, _)))),
        ("Ctrl+E", 0x65, false, false, |p| matches!(p.dialog, Some((Kind::Attributes, _)))),
        ("Ctrl+I", 0x69, false, false, |p| p.fx.applying),
        ("Ctrl+Shift+N", 0x4e, true, false, |p| p.doc.hist.can_undo() && inked(&p.doc.img) == 0),
        ("Ctrl+G", 0x67, false, true, |p| !p.kept.grid),
        ("Ctrl++", 0x2b, true, true, |p| p.zoom > view::ACTUAL),
        ("Ctrl+-", 0x2d, false, true, |p| p.zoom < view::ACTUAL),
        ("Ctrl+0", 0x30, false, true, |p| p.zoom == view::ACTUAL),
        ("Ctrl+1", 0x31, false, true, |p| p.zoom == view::ACTUAL),
    ];
    for (name, sym, shift, stays, acted) in cases {
        let mut ctx = test_ctx();
        let zoom = match name {
            "Ctrl+0" | "Ctrl+1" => Zoom::times(4),
            _ => view::ACTUAL,
        };
        let mut p = typing(&mut ctx, zoom);
        p.event(MAIN, ctrl(sym, shift), &mut ctx);
        assert!(acted(&p), "{name}");
        assert_eq!(p.doc.text_box.is_some(), stays, "{name}: the box");
        if !stays && name != "Ctrl+Shift+N" {
            assert!(inked(&p.doc.img) > 20, "{name}: the text is on the picture");
        }
    }
}

#[test]
fn the_edit_keys_stay_with_an_open_text_box() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = typing(&mut ctx, view::ACTUAL);
    let mut press = |sym: u32, shift: bool| {
        let reply = p.event(MAIN, ctrl(sym, shift), &mut ctx);
        assert!(p.doc.text_box.is_some() && !p.doc.hist.can_undo());
        assert_eq!((p.tool, p.doc.sel.is_some()), (Tool::Text, false));
        (reply, p.text.edit.text())
    };
    press(0x61, false);
    let (copied, _) = press(0x63, false);
    assert_eq!(copied.copy.as_deref(), Some("Hi"), "Ctrl+A, Ctrl+C");
    let (cut, left) = press(0x78, false);
    assert_eq!((cut.copy.as_deref(), &*left), (Some("Hi"), ""), "Ctrl+X");
    assert_eq!(press(0x78, false).0.copy, None, "nothing is selected");
    assert_eq!(press(0x7a, false).1, "Hi", "Ctrl+Z");
    assert_eq!(press(0x79, false).1, "", "Ctrl+Y");
    assert_eq!(press(0x7a, false).1, "Hi", "Ctrl+Z");
    assert_eq!(press(0x5a, true).1, "", "Ctrl+Shift+Z");
    let (pasted, _) = press(0x76, false);
    assert!(pasted.paste && !pasted.paste_image, "Ctrl+V");
}

/// `cursor` is a byte offset; below 0 hides the caret.
fn composing(p: &mut Paint, ctx: &Ctx, text: &str, cursor: i32) -> Canvas {
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    c.set_preedit(reprisekit::textedit::Preedit::new(text.into(), cursor, cursor));
    p.draw(MAIN, &mut c, ctx);
    c
}

#[test]
fn text_being_composed_shows_underlined_at_the_text_boxs_caret() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (480, 320), 16, (10, 10), (90, 25));
    p.doc.primary = 0xFFFF_0000;
    typed(&mut p, &mut ctx, "Hi");
    let before = composing(&mut p, &ctx, "", 0).take_spot().expect("a spot");
    let mut c = composing(&mut p, &ctx, "abc", 3);
    let spot = c.take_spot().expect("a spot");
    assert!(spot.multiline);
    assert_eq!(spot.field, before.field);
    assert_eq!(spot.surrounding, before.surrounding);
    let around = spot.surrounding.as_ref().expect("the box's text");
    assert_eq!((&*around.text, around.cursor), ("Hi", 2));
    assert!(spot.caret.x > before.caret.x + 10, "{spot:?}, {before:?}");
    assert_eq!(spot.caret.height, p.text.line_h());
    assert_eq!(p.text.edit.text(), "Hi", "nothing is typed yet");

    let mut other = text_box(&mut ctx, (480, 320), 16, (10, 10), (90, 25));
    other.doc.primary = 0xFFFF_0000;
    typed(&mut other, &mut ctx, "Hiabc");
    let mut plain = composing(&mut other, &ctx, "", 0);
    let typed_caret = plain.take_spot().expect("a spot").caret;
    assert_eq!(spot.caret, typed_caret, "the caret ends the text");
    let (w, h) = ctx.size;
    let line: Vec<(i32, i32)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| c.get(x, y) != plain.get(x, y))
        .collect();
    let (from, to) = (line[0], line[line.len() - 1]);
    assert_eq!(from.1, to.1, "only a line one px thick differs");
    assert_eq!((from.0, to.0 + 1), (before.caret.x, spot.caret.x));
    assert!(line.iter().all(|&(x, y)| c.get(x, y) == 0xFFFF_0000));
}

#[test]
fn a_clicked_box_grows_with_the_text_being_composed_and_lands_only_what_was_typed() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut open = || {
        let mut p = Paint::new(None);
        p.doc.img = Bitmap::new(200, 100, WHITE);
        pick(&mut p, &mut ctx, Tool::Text);
        drag(&mut p, &mut ctx, (10, 10), (10, 10), BTN_LEFT);
        typed(&mut p, &mut ctx, "Hi");
        p
    };
    let (mut p, mut plain) = (open(), open());
    let b = p.doc.text_box.expect("the box is open");
    let field = composing(&mut p, &ctx, "", 0).take_spot().map(|s| s.field);
    let small = p.text.fit(b);
    let long = "a long run of text to compose in rows";
    let mut c = composing(&mut p, &ctx, long, -1);
    let grown = p.text.fit(b);
    assert_eq!(grown.right(), 200, "as wide as the picture lets it");
    assert!(grown.height > small.height, "then in rows");
    assert_eq!(c.take_spot().map(|s| s.field), field);
    let all = p.doc.img.bounds();
    let hidden = p.shown(all, true) == p.shown(all, false);
    assert!(hidden, "the input method hides the caret");
    for p in [&mut p, &mut plain] {
        drag(p, &mut ctx, (190, 90), (190, 90), BTN_LEFT);
        assert!(p.doc.text_box.is_none());
    }
    assert_eq!(p.doc.img, plain.doc.img);
}

#[test]
fn composed_text_reaches_the_layer_and_lands_when_committed() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = typing(&mut ctx, view::ACTUAL);
    at_output(&mut p, 1.5, &mut ctx);
    let layer = |p: &mut Paint, text: &str| {
        composing(p, &ctx, text, text.len() as i32);
        let at = p.layer(MAIN).expect("the picture's layer").scaled_by(1.5);
        let mut c = Canvas::new(at.width as u32, at.height as u32);
        p.draw_layer(MAIN, &mut c, &ctx);
        (p.layer_key(MAIN, &ctx), c.pixels)
    };
    let (key, px) = layer(&mut p, "");
    let (composed_key, composed_px) = layer(&mut p, "ab");
    assert_ne!(key, composed_key, "a changed key draws the layer again");
    assert!(px != composed_px);
    assert_eq!(layer(&mut p, "ab").0, composed_key, "as it was");
    let commit = Event::Key(KeyInput {
        sym: 0,
        utf8: Some("ab".into()),
        mods: Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert("ab".into())),
    });
    p.event(MAIN, commit, &mut ctx);
    assert_eq!(p.text.edit.text(), "Hiab");
}

#[test]
fn the_menu_keys_take_the_input_method_off_the_text_box() {
    reprisekit::pins::fonts();
    for mut ctx in [test_ctx(), glass_ctx((1000, 600))] {
        let mut p = typing(&mut ctx, view::ACTUAL);
        let mut spot = |sym: u32| {
            p.event(MAIN, key(sym, false), &mut ctx);
            composing(&mut p, &ctx, "", 0).take_spot()
        };
        assert_eq!(spot(keysym::F10), None, "letters pick a menu");
        assert!(spot(keysym::F10).is_some());
    }
}

#[test]
fn escape_or_a_press_while_text_is_composed_leaves_the_text_box_as_it_is() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = typing(&mut ctx, view::ACTUAL);
    composing(&mut p, &ctx, "ab", 2);
    let (caret, (x, y)) = (p.text.edit.caret(), at(&p, &p.lay(&ctx), 11, 15));
    for button in [BTN_LEFT, BTN_MIDDLE] {
        let pasted = p.event(MAIN, press(x, y, button), &mut ctx).paste_primary;
        assert_eq!((p.text.edit.caret(), pasted), (caret, false), "button {button}");
        p.event(MAIN, release(x, y, button), &mut ctx);
    }
    p.event(MAIN, key(keysym::ESCAPE, false), &mut ctx);
    assert!(p.doc.text_box.is_some());
    assert_eq!(p.text.edit.text(), "Hi");
    composing(&mut p, &ctx, "", 0);
    p.event(MAIN, key(keysym::ESCAPE, false), &mut ctx);
    assert!(p.doc.text_box.is_none(), "with nothing composed it closes");
}

/// Draws the layer again in window rect `r` alone, as the host does.
fn layer_in(p: &mut Paint, c: &mut Canvas, r: Rect, d: f64, ctx: &Ctx) {
    let at = p.layer(MAIN).expect("the picture's layer").scaled_by(d);
    let from = |v: i32| (f64::from(v) * d).floor() as i32;
    let to = |v: i32| (f64::from(v) * d).ceil() as i32;
    let (x, y) = (from(r.x), from(r.y));
    let part = Rect::new(x - at.x, y - at.y, to(r.right()) - x, to(r.bottom()) - y);
    c.with_clip(part, |c| {
        c.clear_rect(part);
        p.draw_layer(MAIN, c, ctx);
    });
}

#[test]
fn a_blink_redraws_the_layer_only_around_the_caret() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    for d in [1.25, 1.5] {
        for zoom in [Zoom::over(2), view::ACTUAL, Zoom::times(4)] {
            let mut p = typing(&mut ctx, zoom);
            at_output(&mut p, d, &mut ctx);
            let caret = caret_of(&mut p, &ctx).expect("the caret shows");
            let at = p.layer(MAIN).expect("the picture's layer").scaled_by(d);
            let mut layer = |on: bool, kept: Option<Canvas>| {
                ctx.caret_on = on;
                match kept {
                    None => {
                        let mut c = Canvas::new(at.width as u32, at.height as u32);
                        p.draw_layer(MAIN, &mut c, &ctx);
                        c
                    }
                    Some(mut c) => {
                        layer_in(&mut p, &mut c, caret, d, &ctx);
                        c
                    }
                }
            };
            let (shown, hidden) = (layer(true, None), layer(false, None));
            assert!(shown != hidden, "{d} {zoom:?}: the caret shows in the layer");
            assert!(layer(false, Some(shown)) == hidden, "{d} {zoom:?}");
        }
    }
}

#[test]
fn a_text_box_right_of_the_view_draws() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(160, 100, WHITE);
    p.text.font.opaque = true;
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (90, 25), BTN_LEFT);
    let view = Rect::new(0, 0, 5, 20);
    for caret_on in [false, true] {
        assert_eq!(p.shown(view, caret_on), p.doc.composite(view));
    }
}

/// In Tahoma of `px`, dragged out from `from` to `to` on a white picture.
fn text_box(ctx: &mut Ctx, (w, h): (i32, i32), px: u32, from: (i32, i32), to: (i32, i32)) -> Paint {
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(w, h, WHITE);
    pick(&mut p, ctx, Tool::Text);
    p.text.font = textbox::Font { family: "Tahoma".into(), px, ..textbox::Font::default() };
    drag(&mut p, ctx, from, to, BTN_LEFT);
    p
}

#[test]
fn a_paste_keeps_the_lines_that_start_on_the_picture_and_counts_a_replaced_selection_out() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (480, 320), 16, (10, 10), (90, 25));
    let most = ((320 - 10) / p.text.line_h() + 1) as usize;
    p.event(MAIN, Event::Pasted("x\n".repeat(100_000).into()), &mut ctx);
    assert_eq!(p.text.edit.lines().len(), most);
    p.text.edit.select_all();
    let again = vec!["y"; most].join("\n");
    p.event(MAIN, Event::Pasted(again.clone().into()), &mut ctx);
    assert_eq!(p.text.edit.text(), again);
}

#[test]
fn a_wrapped_box_fits_draws_and_places_its_caret_as_pinned() {
    reprisekit::pins::fonts();
    let text =
        "The quick brown fox jumps over the lazy dog.\nA wordtoolongforoneofthisboxsrows, then j";
    let bytes = |b: &[u8]| {
        (b.iter())
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100_0000_01b3))
    };
    let mut got = Vec::new();
    for (name, to) in [("dragged", (90, 25)), ("clicked", (10, 10))] {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(160, 200, WHITE);
        pick(&mut p, &mut ctx, Tool::Text);
        p.text.font = textbox::Font {
            family: "Tahoma".into(),
            px: 16,
            italic: true,
            ..textbox::Font::default()
        };
        drag(&mut p, &mut ctx, (10, 10), to, BTN_LEFT);
        p.event(MAIN, Event::Pasted(text.into()), &mut ctx);
        let fit = p.text.fit(p.doc.text_box.expect("the box is open"));
        assert!(fit.height >= 4 * p.text.line_h(), "the text wraps: {fit:?}");
        let mut carets = Vec::new();
        for (line, l) in text.lines().enumerate() {
            for col in 0..=l.len() {
                (p.text.edit).place(reprisekit::controls::multiedit::Pos { line, col }, false);
                carets.push(p.text.caret(fit.width));
            }
        }
        let cover = |h: i32| -> Vec<u8> {
            let text = p.text.drawn(fit.width, h, BLACK);
            text.px.iter().map(|p| (p >> 24) as u8).collect()
        };
        let (whole, cut) = (cover(fit.height), cover(fit.height / 2));
        got.extend([
            (format!("{name} fit"), bytes(format!("{fit:?}").as_bytes())),
            (format!("{name} carets"), bytes(format!("{carets:?}").as_bytes())),
            (format!("{name} cover"), bytes(&whole)),
            (format!("{name} cover cut"), bytes(&cut)),
        ]);
    }
    reprisekit::check_pins!("wrapped-box", &got);
}

#[test]
fn a_long_pasted_line_keeps_what_the_box_can_hold_and_a_redraw_wraps_nothing() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (200, 200), 16, (10, 10), (90, 25));
    let b = p.doc.text_box.expect("the box is open");
    let most = ((200 - b.y) / p.text.line_h() + 1) as usize * b.width as usize;
    p.event(MAIN, Event::Pasted("x".repeat(1 << 20).into()), &mut ctx);
    let kept = p.text.edit.text().chars().count();
    assert_eq!(kept, most, "the box's lines times its width in chars land");
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    p.draw(MAIN, &mut c, &ctx);
    reprisekit::controls::multiedit::take_wrapped();
    p.draw(MAIN, &mut c, &ctx);
    p.draw(MAIN, &mut c, &ctx);
    assert_eq!(reprisekit::controls::multiedit::take_wrapped(), 0);
}

#[test]
fn a_long_wrapped_paste_inks_a_box_cut_to_the_picture() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (480, 320), 16, (10, 10), (90, 25));
    p.event(MAIN, Event::Pasted("x".repeat(5_000).into()), &mut ctx);
    let fit = p.text.fit(p.doc.text_box.expect("the box is open"));
    assert!(fit.bottom() > 320, "the wrapped rows run past the picture: {fit:?}");
    let b = p.text_ink_box().expect("the box is open");
    assert_eq!(b.bottom(), 320);
    let all = p.doc.img.bounds();
    assert_ne!(p.shown(all, true), p.doc.composite(all));
}

#[test]
fn typed_text_wraps_at_the_box_and_lands_with_the_same_breaks() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (160, 100), 13, (10, 10), (90, 25));
    let b = p.doc.text_box.unwrap();
    typed(&mut p, &mut ctx, "the quick brown fox jumps over");
    let lh = p.text.line_h();
    let fit = p.text.fit(b);
    assert_eq!(p.text.edit.lines().len(), 1, "one line, wrapped");
    assert!(fit.height >= 3 * lh, "it wraps into rows: {fit:?}");
    assert_eq!(fit.width, b.width);
    let last = fit.height - lh;
    assert_eq!(p.text.caret(b.width).y, last);
    p.event(MAIN, key(reprisekit::textedit::keysym::UP, false), &mut ctx);
    assert_eq!(p.text.caret(b.width).y, last - lh);
    let shown = p.shown(fit, false);
    for row in 0..3 {
        let inked = (0..fit.width)
            .flat_map(|x| (row * lh..(row + 1) * lh).map(move |y| (x, y)))
            .filter(|&(x, y)| shown.get(x, y).is_some_and(|v| v != WHITE))
            .count();
        assert!(inked > 10, "row {row} holds text: {inked} pixels");
    }
    drag(&mut p, &mut ctx, (150, 90), (150, 90), BTN_LEFT);
    assert!(p.doc.text_box.is_none());
    for y in 0..fit.height {
        for x in 0..fit.width {
            assert_eq!(
                p.doc.img.get(fit.x + x, fit.y + y),
                shown.get(x, y),
                "the picture holds the box's rows at ({x}, {y})"
            );
        }
    }
    let c = Canvas::from_pixels(160, 100, p.doc.img.px.clone());
    reprisekit::check_pins!("textbox", &[("wrapped".into(), fnv(&c))]);
}

#[test]
fn typing_in_a_text_box_draws_the_box_as_a_whole_frame_does() {
    reprisekit::pins::fonts();
    for (look, scale) in [
        (Interface::Classic, 1),
        (Interface::Classic, 2),
        (Interface::Blue, 1),
        (Interface::Glass, 1),
        (Interface::Glass, 2),
    ] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        // A click opens a box that grows to the right, then down.
        let mut p = text_box(&mut ctx, (300, 200), 13, (150, 20), (150, 20));
        let target = reprisekit::raster::Target::plain(scale);
        let mut w = FrameCheck::new(&mut p, MAIN, target, &mut ctx);
        let shift_left = KeyInput::pressed(keysym::LEFT, None, Mods::SHIFT);
        let keys = ("words that wrap in the box".chars()).map(letter);
        let keys = keys.chain([Event::Key(shift_left), key(keysym::UP, false)]);
        let mut parts = 0;
        for ev in keys {
            match w.event(&mut p, ev.clone(), &mut ctx) {
                Frame::Parts(..) => parts += 1,
                // The first pick lights the ribbon's Cut and Copy.
                other => assert_eq!(other, Frame::Whole, "{look:?}: {ev:?}"),
            }
            let Event::Key(k) = ev else { continue };
            assert_eq!(w.event(&mut p, Event::KeyUp(k), &mut ctx), Frame::None);
        }
        assert!(parts > 24, "{look:?} at {scale}: {parts} of 28 frames drew parts");
    }
}

const DRAGS: [(&str, Option<Tool>); 14] = [
    ("hover", None),
    ("pencil", Some(Tool::Pencil)),
    ("brush", Some(Tool::Brush)),
    ("eraser", Some(Tool::Eraser)),
    ("airbrush", Some(Tool::Airbrush)),
    ("line", Some(Tool::Line)),
    ("curve", Some(Tool::Curve)),
    ("polygon", Some(Tool::Polygon)),
    ("rectangle", Some(Tool::Rect)),
    ("ellipse", Some(Tool::Ellipse)),
    ("select", Some(Tool::Select)),
    ("free select", Some(Tool::FreeSelect)),
    ("move", Some(Tool::Select)),
    ("text", Some(Tool::Text)),
];

/// One of [`DRAGS`] over a 300x200 picture at scale `d`.
fn dragged(of: (&str, Option<Tool>), d: f64, zoom: Zoom, ctx: &mut Ctx) -> (Paint, Vec<Event>) {
    let (name, tool) = of;
    let mut p = Paint::new(None);
    at_output(&mut p, d, ctx);
    p.doc.img = Bitmap::new(300, 200, WHITE);
    p.doc.img.fill_rect(Rect::new(20, 20, 90, 60), 0x80FF_0000);
    p.pick_tool(tool.unwrap_or(Tool::Pencil));
    p.zoom_to(zoom, Some((0, 0)), ctx);
    p.event(MAIN, Event::Resized, ctx);
    match name {
        "move" => drop(drag(&mut p, ctx, (10, 10), (60, 50), BTN_LEFT)),
        "text" => {
            drag(&mut p, ctx, (10, 10), (110, 60), BTN_LEFT);
            typed(&mut p, ctx, "some words that wrap");
        }
        _ => {}
    }
    let l = p.lay(ctx);
    let to = |(x, y)| at(&p, &l, x, y);
    let from = to((24, 24));
    // Out of the view and back, and a jump longer than any tip.
    let path = [(30, 26), (31, 60), (90, 40), (-40, 30), (50, 900), (40, 40), (45, 25)];
    let mut evs = vec![motion(from.0, from.1)];
    evs.extend(tool.map(|_| press(from.0, from.1, BTN_LEFT)));
    evs.extend(path.map(to).map(|(x, y)| motion(x, y)));
    if name == "airbrush" {
        evs.push(Event::Tick);
    }
    if name == "hover" && l.ribbon.is_none() {
        let (x, y) = tool_point(&p, ctx, Tool::Brush);
        evs.splice(1..1, [motion(x, y), Event::Pointer(PointerInput::Leave)]);
    }
    (p, evs)
}

#[test]
fn the_pointer_over_the_picture_and_a_drag_draw_what_they_change() {
    reprisekit::pins::fonts();
    for (look, d, zoom) in [
        (Interface::Classic, 2.0, view::ACTUAL),
        (Interface::Glass, 1.0, Zoom::over(2)),
        (Interface::Classic, 1.25, Zoom::times(3)),
        (Interface::Classic, 1.5, Zoom::over(2)),
    ] {
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        for of in DRAGS {
            let (name, (mut p, evs)) = (of.0, dragged(of, d, zoom, &mut ctx));
            let mut w = FrameCheck::at_scale(&mut p, MAIN, d, &mut ctx);
            let mut last = Frame::None;
            for ev in evs {
                last = w.event(&mut p, ev, &mut ctx);
            }
            assert!(matches!(last, Frame::Parts(..)), "{look:?} {d} {name}: {last:?}");
        }
    }
}

/// In a box clicked at (10, 10) on a white 300x60 picture, with the text toolbar's access keys
/// `keys` pressed.
fn typed_with(keys: &str, px: u32, text: &str) -> Canvas {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(300, 60, WHITE);
    p.text.font = textbox::Font { family: "Tahoma".into(), px, ..textbox::Font::default() };
    pick(&mut p, &mut ctx, Tool::Text);
    for k in keys.chars() {
        p.event(FONTS, alt(k), &mut ctx);
    }
    drag(&mut p, &mut ctx, (10, 10), (10, 10), BTN_LEFT);
    typed(&mut p, &mut ctx, text);
    drag(&mut p, &mut ctx, (295, 55), (295, 55), BTN_LEFT);
    assert!(p.doc.text_box.is_none());
    Canvas::from_pixels(300, 60, p.doc.img.px.clone())
}

/// Of non-white pixels, in any row.
fn longest_run(c: &Canvas) -> i32 {
    let mut best = 0;
    for y in 0..c.height as i32 {
        let mut run = 0;
        for x in 0..c.width as i32 {
            run = if c.get(x, y) != WHITE { run + 1 } else { 0 };
            best = best.max(run);
        }
    }
    best
}

#[test]
fn italic_and_underline_on_the_text_toolbar_slant_and_underline_typed_text() {
    reprisekit::pins::fonts();
    let plain = typed_with("", 12, "Hi");
    let italic = typed_with("i", 12, "Hi");
    let under = typed_with("u", 12, "Hi");
    let both = typed_with("biu", 12, "Hi");
    assert_ne!(fnv(&plain), fnv(&italic));
    let (bare, lined) = (longest_run(&plain), longest_run(&under));
    assert!(
        lined >= 10 && lined > bare,
        "an underline runs under the whole word: {lined} against {bare}"
    );
    let emoji = typed_with("biu", 24, "Hi👨‍👩‍👧🇭🇺👍🏽 ok");
    let got = [plain, italic, under, both, emoji].into_iter().zip([
        "plain",
        "italic",
        "underline",
        "bold italic underline",
        "emoji",
    ]);
    let got: Vec<_> = got.map(|(c, n)| (n.to_string(), fnv(&c))).collect();
    reprisekit::check_pins!("fonts", &got);
}

/// The darkness of every pixel, summed.
fn ink(c: &Canvas) -> u64 {
    c.pixels.iter().map(|p| u64::from(255 - (p & 0xFF))).sum()
}

#[test]
fn a_clicked_box_grows_to_hold_slanted_text_whole() {
    reprisekit::pins::fonts();
    let upright = typed_with("", 36, "jHHHHHH");
    let slanted = typed_with("i", 36, "jHHHHHH");
    assert_ne!(fnv(&upright), fnv(&slanted));
    assert_eq!(
        ink(&slanted),
        ink(&upright),
        "the slant moves rows without cutting any: the j's tail and the last H's top stay"
    );
}

#[test]
fn a_click_opens_a_line_tall_box_that_widens_as_text_is_typed() {
    reprisekit::pins::fonts();
    let mut ctx = test_ctx();
    let mut p = text_box(&mut ctx, (160, 100), 13, (20, 10), (20, 10));
    let lh = p.text.line_h();
    let open = p.text.fit(p.doc.text_box.expect("a click opens a box"));
    assert_eq!((open.x, open.y, open.height), (20, 10, lh), "one line tall at the click");
    assert!(open.width >= 13, "room for a character: {open:?}");
    typed(&mut p, &mut ctx, "Hi there friend");
    let one = p.text.fit(p.doc.text_box.unwrap());
    assert!(one.width > open.width, "the box widens: {one:?}");
    assert_eq!((one.x, one.height), (20, lh), "one row, still at the click");
    let shown = p.shown(one, false);
    let inked = (0..one.width)
        .flat_map(|x| (0..lh).map(move |y| (x, y)))
        .filter(|&(x, y)| shown.get(x, y).is_some_and(|v| v != WHITE))
        .count();
    assert!(inked > 30, "the text shows: {inked} pixels");
    drag(&mut p, &mut ctx, (60, 14), (60, 14), BTN_LEFT);
    typed(&mut p, &mut ctx, " and some more words");
    let wide = p.text.fit(p.doc.text_box.unwrap());
    assert_eq!(wide.right(), 160, "it stops at the picture's right edge");
    assert!(wide.height >= 2 * lh, "and wraps there: {wide:?}");
    p.event(MAIN, key(reprisekit::textedit::keysym::RETURN, false), &mut ctx);
    let down = p.text.fit(p.doc.text_box.unwrap());
    assert_eq!(down.height, wide.height + lh);
    drag(&mut p, &mut ctx, (150, 90), (150, 90), BTN_LEFT);
    assert!(p.doc.text_box.is_none());
    assert!(p.doc.hist.can_undo(), "the text is on the picture");
}

#[test]
fn the_magnifiers_zoom_labels_keep_the_100_percent_font_until_the_box_doubles() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut at_100 = None;
        for pct in [100, 150, 200] {
            let mut ctx = test_ctx();
            ctx.size = (560, 800);
            ctx.theme = Theme::default().with_text_size(pct);
            ctx.text_size = pct;
            for n in view::MAGNIFY {
                let g = view::zoom_glyph(&format!("{n}x"), s, &ctx);
                let (w, h) = (32 * s, 12 * s);
                let inked = |x: i32, y: i32| g.pixels[(y * w + x) as usize] >> 24 != 0;
                assert!(
                    (0..w).all(|x| !inked(x, 0) && !inked(x, h - 1))
                        && (0..h).all(|y| !inked(0, y) && !inked(w - 1, y)),
                    "{n}x at {pct}% and scale {s} keeps clear of its cell's edges"
                );
            }
            let mut p = Paint::new(None);
            pick(&mut p, &mut ctx, Tool::Magnifier);
            let r = toolbox::layout(&p.toolbox(None, &ctx), p.lay(&ctx).tools).well;
            let mut c = Canvas::with_scale(560, 800, s);
            ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
            if std::env::var_os("REPRISE_PAINT_PREVIEW").is_some() {
                reprisekit::raster::write_preview(&c, &format!("paint-zoom-{pct}-{s}"));
            }
            let well = fnv(&c.copy_rect(r));
            assert_eq!(p.box_unit(&ctx), ctx.theme.text.small(), "the box grows at {pct}%");
            if p.box_unit(&ctx) == 1 {
                assert_eq!(
                    *at_100.get_or_insert(well),
                    well,
                    "the zoom labels at {pct}% and scale {s} draw as at 100%"
                );
            }
            got.push((format!("{pct}% {s}"), well));
        }
    }
    reprisekit::check_pins!("zoom", &got);
}

#[test]
fn the_tool_buttons_and_swatches_grow_with_the_text_by_whole_steps() {
    use reprisekit::access::{Tree, accesskit::Role};
    for (pct, tool, swatch) in [(100, 25, 16), (150, 25, 16), (200, 50, 32)] {
        let mut ctx = test_ctx();
        ctx.theme = Theme::default().with_text_size(pct);
        ctx.text_size = pct;
        ctx.size = ctx.theme.text.size(view::INITIAL_SIZE);
        let mut p = Paint::new(None);
        let mut tree = Tree::window("Paint", ctx.size);
        Extended::access(&mut p, MAIN, &mut tree, &ctx);
        let side = |role, name: &str| {
            let id = tree.find(role, name).expect(name);
            let b = tree.get(id).and_then(|n| n.bounds()).expect("bounds");
            ((b.x1 - b.x0) as i32, (b.y1 - b.y0) as i32)
        };
        let fill = view::tool_name(Tool::Fill);
        assert_eq!(side(Role::Button, &fill), (tool, tool), "a tool at {pct}%");
        assert_eq!(side(Role::Button, "Red"), (swatch, swatch), "a swatch at {pct}%");
        let l = p.lay(&ctx);
        let tb = p.toolbox(None, &ctx);
        let lay = toolbox::layout(&tb, l.tools);
        assert!(
            lay.tools.iter().all(|r| l.tools.intersect(r) == *r),
            "the tools fit their column in the first window at {pct}%"
        );
    }
}

#[test]
fn a_window_too_short_for_the_grown_tool_box_keeps_it_at_its_100_percent_size() {
    let mut ctx = test_ctx();
    ctx.theme = Theme::default().with_text_size(200);
    ctx.text_size = 200;
    ctx.size = (960, 540);
    let p = Paint::new(None);
    let l = p.lay(&ctx);
    let tb = p.toolbox(None, &ctx);
    assert_eq!(tb.unit, 1);
    let lay = toolbox::layout(&tb, l.tools);
    assert_eq!((lay.tools[0].width, lay.tools[0].height), (25, 25));
    assert!(lay.well.bottom() <= l.tools.bottom(), "the options well shows");
    assert_eq!(p.palette(&ctx).unit, 1, "the colour box keeps its size with it");
    ctx.size = (960, 900);
    assert_eq!(p.box_unit(&ctx), 2, "a tall, wide window grows both boxes");
    ctx.size = (400, 900);
    assert_eq!(p.box_unit(&ctx), 1, "a window too narrow for the grown swatches");
    let l = p.lay(&ctx);
    let lay = palette::layout(&p.palette(&ctx), l.colors);
    assert!(
        lay.swatches.iter().all(|r| r.right() <= 400),
        "every swatch shows in the narrow window"
    );
}

#[test]
fn opened_and_saved_pictures_go_to_the_recent_files_as_paint_s() {
    let dir = tempfile::tempdir().unwrap();
    let xbel = dir.path().join("recently-used.xbel");
    let (opened, saved_as) = (dir.path().join("opened.png"), dir.path().join("saved.png"));
    file::save(&Bitmap::new(3, 3, WHITE), &opened, &PNG).unwrap();
    let (mut p, mut ctx) = fresh();
    p.recent = Recent::at(DESKTOP, Some(xbel.clone()));
    p.open_driven(Driven::Picked(opened.clone()), &ctx);
    p.recent.settle();
    let mut recent = reprisefs::recent::RecentFiles::at(Some(xbel.clone()));
    assert_eq!(recent.current(10), std::slice::from_ref(&opened));

    std::fs::remove_file(&xbel).unwrap();
    drag(&mut p, &mut ctx, (1, 1), (2, 1), BTN_LEFT);
    p.save();
    p.saveas_driven(Driven::Picked(saved_as.clone()));
    p.recent.settle();
    let marks = recent.bookmarks().to_vec();
    let mut paths: Vec<_> = marks.iter().map(|b| b.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, [opened, saved_as]);
    for b in &marks {
        assert!(
            (b.apps.iter()).any(|(_, exec)| exec.starts_with("'reprise-paint ")),
            "recorded as Paint's: {b:?}"
        );
    }
}

#[test]
fn a_recent_picture_in_the_file_menu_opens_and_exit_moves_below_it() {
    let dir = tempfile::tempdir().unwrap();
    let xbel = dir.path().join("recently-used.xbel");
    let opened = dir.path().join("opened.png");
    file::save(&Bitmap::new(3, 3, WHITE), &opened, &PNG).unwrap();
    let (mut p, ctx) = fresh();
    p.recent = Recent::at(DESKTOP, Some(xbel));
    p.open_driven(Driven::Picked(opened.clone()), &ctx);
    p.command(menu::title::FILE, menu::row::NEW, &ctx);
    p.recent.settle();
    p.sync_menus();
    let label = |p: &Paint, r: usize| match &p.bar.menus[menu::title::FILE][r] {
        reprisekit::controls::menu::MenuItem::Entry { label, .. } => label.clone(),
        _ => "-".into(),
    };
    assert_eq!(label(&p, menu::row::RECENT), "1 opened.png");
    assert_eq!(p.menu_files.exit_row(), menu::row::RECENT + 2);
    assert_eq!(label(&p, p.menu_files.exit_row()), "Exit");
    assert_eq!(p.path, None);
    p.command(menu::title::FILE, menu::row::RECENT, &ctx);
    assert_eq!(p.path.as_deref(), Some(opened.as_path()));
}

#[test]
fn the_ribbon_app_menu_follows_a_reorder_of_the_recent_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    p.recent = Recent::at(DESKTOP, Some(dir.path().join("recently-used.xbel")));
    let [a, b] = ["a.png", "b.png"].map(|n| dir.path().join(n));
    let open = |p: &mut Paint, f: &Path| {
        p.open_driven(Driven::Picked(f.to_path_buf()), &ctx);
        p.recent.settle();
        p.sync_menus();
        p.sync_ribbon(&ctx, Some(1));
    };
    for f in [&a, &b] {
        file::save(&Bitmap::new(3, 3, WHITE), f, &PNG).unwrap();
    }
    let row = |p: &Paint, label: &str| {
        (p.ribbon.app_menu.iter())
            .position(|m| matches!(m, MenuItem::Entry { label: l, .. } if l == label))
    };
    open(&mut p, &a);
    open(&mut p, &b);
    assert!(row(&p, "1 b.png").is_some() && row(&p, "2 a.png").is_some());
    open(&mut p, &a);
    assert_eq!(row(&p, "1 b.png"), None);
    let picked = row(&p, "2 b.png").expect("b.png second");
    p.ribbon_act(ribbon::Action::App(picked), &ctx);
    assert_eq!(p.path.as_deref(), Some(b.as_path()));

    let keys = (p.ribbon.app_menu.iter()).filter_map(|m| match m {
        MenuItem::Entry { label, mnemonic: Some(at), .. } => label[*at..].chars().next(),
        _ => None,
    });
    let mut keys: Vec<char> = keys.map(|k| k.to_ascii_lowercase()).collect();
    let all = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), all, "one row for each access key of {keys:?}");
}

#[test]
fn page_setup_and_print_sit_above_exit_in_the_file_menu() {
    let file = &menu::menus()[menu::title::FILE].1;
    let label = |r: usize| match &file[r] {
        reprisekit::controls::menu::MenuItem::Entry { label, .. } => label.clone(),
        _ => String::new(),
    };
    assert_eq!(label(menu::row::PAGE_SETUP), "Page Setup...");
    assert_eq!(label(menu::row::PREVIEW), "Print Preview...");
    assert_eq!(label(menu::row::PRINT), "Print...");
    assert_eq!(label(menu::row::RECENT), "Exit");
}

#[test]
fn saving_a_read_only_picture_says_so_and_ok_opens_save_as_on_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.path().join("dunes.bmp");
    file::save(&Bitmap::new(3, 3, WHITE), &pic, &Still::Bmp).unwrap();
    std::fs::set_permissions(&pic, std::fs::Permissions::from_mode(0o400)).unwrap();
    let bytes = std::fs::read(&pic).unwrap();
    let mut p = Paint::new(Some(pic.clone()));
    p.doc.dirty = true;
    let reply = p.answered(Prompt::SaveChanges(Then::Quit), Some(0));
    assert!(!reply.quit);
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::ReadOnly(Some(Then::Quit)));
    assert!(prompt_text(&p).is_some_and(|t| t.starts_with("dunes.bmp is read-only.\n")));
    answer(&mut p, Some(0));
    let (dlg, _) = p.saveas.as_ref().expect("OK opens Save As");
    assert_eq!((dlg.file_name(), dlg.filter()), ("dunes.bmp", 3));
    assert_eq!(p.after_save, Some(Then::Quit));
    assert_eq!(std::fs::read(&pic).unwrap(), bytes);
}

#[test]
fn save_as_onto_a_read_only_picture_says_so_before_asking_to_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.path().join("dunes.png");
    file::save(&Bitmap::new(3, 3, WHITE), &pic, &PNG).unwrap();
    std::fs::set_permissions(&pic, std::fs::Permissions::from_mode(0o400)).unwrap();
    let bytes = std::fs::read(&pic).unwrap();
    let mut p = Paint::new(None);
    p.saveas_dialog();
    p.saveas_driven(Driven::Picked(pic.clone()));
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::NotSaved);
    assert!(prompt_text(&p).is_some_and(|t| t.starts_with("dunes.png is read-only.\n")));
    assert!(p.saveas.is_some());
    assert_eq!(std::fs::read(&pic).unwrap(), bytes);
}

/// `dunes.bmp`, read-only.
fn read_only_picture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.path().join("dunes.bmp");
    file::save(&Bitmap::new(3, 3, WHITE), &pic, &Still::Bmp).unwrap();
    std::fs::set_permissions(&pic, std::fs::Permissions::from_mode(0o400)).unwrap();
    (dir, pic)
}

#[test]
fn saving_a_copy_out_of_a_zip_asks_to_update_it_and_no_opens_save_as() {
    let (dir, pic) = read_only_picture();
    let bytes = std::fs::read(&pic).unwrap();
    let mut p = Paint::new(Some(pic.clone()));
    p.zip_entry = Some((out_of(&dir.path().join("Photos.zip"), &pic), false));
    p.doc.dirty = true;
    p.save();
    let (what, _) = prompt_up(&p).expect("the update box");
    assert_eq!(what, Prompt::Update(None));
    assert_eq!(
        prompt_text(&p).as_deref(),
        Some(
            "dunes.bmp came out of the compressed folder Photos.zip.\n\
             Do you want to update Photos.zip with your changes?"
        )
    );
    answer(&mut p, Some(1));
    let (dlg, _) = p.saveas.as_ref().expect("No opens Save As");
    assert_eq!(dlg.file_name(), "dunes.bmp");
    assert_eq!(std::fs::read(&pic).unwrap(), bytes);
}

/// The file in `zip` that the picture `copy` came out of.
fn out_of(zip: &Path, copy: &Path) -> ZipEntry {
    let seen = Some(Sum::of(&std::fs::read(copy).unwrap()));
    ZipEntry { zip: zip.into(), inner: copy.file_name().unwrap().into(), seen }
}

/// A zip holding `dunes.bmp`, the read-only picture beside it.
fn zip_of(dir: &Path, name: &str) -> PathBuf {
    let zip = dir.join("Photos.zip");
    let made = std::process::Command::new("bsdtar")
        .args(["-c", "--format", "zip", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(dir)
        .arg(name)
        .status()
        .expect("bsdtar");
    assert!(made.success());
    zip
}

fn held(zip: &Path, name: &str) -> Vec<u8> {
    let entry = std::process::Command::new("bsdtar")
        .args(["-x", "-O", "-f"])
        .arg(zip)
        .arg(name)
        .output()
        .expect("bsdtar");
    assert!(entry.status.success());
    entry.stdout
}

fn finish_zip_save(p: &mut Paint) -> Reply {
    let mut ended = None;
    until("the save's end", || {
        if let Woke::Ended(e) = p.zip_save.wake() {
            ended = Some(e);
        }
        ended.is_some()
    });
    p.zip_saved(ended.unwrap())
}

#[test]
fn closing_a_changed_copy_out_of_a_zip_asks_once_and_yes_updates_the_zip_then_quits() {
    let (dir, pic) = read_only_picture();
    let zip = zip_of(dir.path(), "dunes.bmp");
    let mut p = Paint::new(Some(pic.clone()));
    p.zip_entry = Some((out_of(&zip, &pic), false));
    p.doc.img.set(1, 1, BLACK);
    p.doc.dirty = true;
    p.confirm(Then::Quit);
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::Quit));
    assert_eq!(
        prompt_text(&p).as_deref(),
        Some(
            "The picture in the dunes.bmp file has changed.\nDo you want to update the compressed folder Photos.zip with the changes?"
        )
    );
    answer(&mut p, Some(0));
    assert!(prompt_up(&p).is_none());
    assert!(p.zip_save.running());
    let reply = finish_zip_save(&mut p);
    assert!(reply.quit);
    assert!(!p.doc.dirty);
    let saved = file::decode(&held(&zip, "dunes.bmp")).unwrap();
    assert_eq!(saved, p.doc.img);
}

#[test]
fn a_jxl_copy_out_of_a_zip_encodes_on_the_worker_then_updates_the_zip() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.file("dunes.jxl", b"old");
    let zip = zip_of(dir.path(), "dunes.jxl");
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, _, _| Ok(b"new".to_vec().into());
    p.wait = std::time::Duration::ZERO;
    p.path = Some(pic.clone());
    p.zip_entry = Some((out_of(&zip, &pic), true));
    p.doc.dirty = true;
    p.save();
    assert!(p.saving.is_some() && !p.zip_save.running());
    land_save(&mut p, &mut ctx);
    assert!(p.zip_save.running());
    finish_zip_save(&mut p);
    assert!(!p.doc.dirty);
    assert_eq!(held(&zip, "dunes.jxl"), b"new");
}

#[test]
fn a_close_pressed_during_a_jxl_save_into_a_zip_quits_once_the_zip_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.file("dunes.jxl", b"old");
    let zip = zip_of(dir.path(), "dunes.jxl");
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, _, _| Ok(b"new".to_vec().into());
    p.wait = std::time::Duration::ZERO;
    p.path = Some(pic.clone());
    p.zip_entry = Some((out_of(&zip, &pic), true));
    p.doc.dirty = true;
    p.save();
    p.event(MAIN, Event::CloseRequest, &mut ctx);
    let reply = land_save(&mut p, &mut ctx);
    assert!(!reply.quit && p.zip_save.running());
    assert!(prompt_up(&p).is_none());
    assert!(finish_zip_save(&mut p).quit);
}

#[test]
fn a_save_whose_encoder_refused_the_color_profile_says_so_and_a_close_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let said = "Paint saved the picture without its color profile, which the JPEG XL encoder \
                cannot read. Its colors may look different.";
    for zipped in [false, true] {
        let pic = dir.file("dunes.jxl", b"old");
        let mut p = Paint::new(None);
        p.encoder = |_, _, _| {
            Ok(reprisefs::stillfile::Coded { bytes: b"new".to_vec(), profile_refused: true })
        };
        p.wait = std::time::Duration::ZERO;
        p.path = Some(pic.clone());
        p.stamp = Stamp::of(&pic);
        if zipped {
            let zip = zip_of(dir.path(), "dunes.jxl");
            p.zip_entry = Some((out_of(&zip, &pic), true));
        }
        p.doc.dirty = true;
        p.save();
        p.event(MAIN, Event::CloseRequest, &mut ctx);
        let landed = match (land_save(&mut p, &mut ctx), zipped) {
            (reply, false) => reply,
            (_, true) => finish_zip_save(&mut p),
        };
        assert!(!landed.quit && !p.doc.dirty, "zipped: {zipped}");
        assert_eq!(prompt_text(&p).as_deref(), Some(said), "zipped: {zipped}");
    }
}

#[test]
fn a_second_save_while_a_jxl_encodes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut p, mut ctx) = fresh();
    p.encoder = |_, _, _| Ok(b"jxl".to_vec().into());
    p.wait = std::time::Duration::ZERO;
    p.doc.dirty = true;
    let (first, second) = (dir.path().join("a.jxl"), dir.path().join("b.jxl"));
    p.path = Some(first.clone());
    p.save();
    p.path = Some(second.clone());
    p.save();
    land_save(&mut p, &mut ctx);
    assert!(first.exists() && !second.exists());
}

#[test]
fn save_as_keeps_its_jpeg_quality_only_once_the_file_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let jpg = dir.file("cat.jpg", b"old");
    let mut p = Paint::new(None);
    p.doc.dirty = true;
    let fifty = 3;
    for (button, quality) in [(1, repriseapp::saveas::DEFAULT_QUALITY), (0, 50)] {
        p.saveas_dialog();
        let (dlg, _) = p.saveas.as_mut().unwrap();
        dlg.set_filter(1);
        dlg.extra_mut().unwrap().set_combo("quality", fifty);
        p.saveas_driven(Driven::Picked(jpg.clone()));
        answer(&mut p, Some(button));
        assert_eq!(p.quality, quality, "after button {button}");
    }
}

#[test]
fn closing_a_changed_gif_out_of_a_zip_asks_the_plain_question_as_yes_opens_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.file("anim.gif", b"old");
    let mut p = Paint::new(None);
    p.path = Some(gif.clone());
    p.zip_entry = Some((out_of(&dir.path().join("Photos.zip"), &gif), false));
    p.doc.dirty = true;
    p.confirm(Then::Quit);
    assert_eq!(
        prompt_text(&p).as_deref(),
        Some("The picture in the anim.gif file has changed.\nDo you want to save the changes?")
    );
}

#[test]
fn after_one_yes_to_updating_the_zip_later_saves_update_it_without_asking() {
    let (dir, pic) = read_only_picture();
    let zip = zip_of(dir.path(), "dunes.bmp");
    let mut p = Paint::new(Some(pic.clone()));
    p.zip_entry = Some((out_of(&zip, &pic), false));
    p.doc.img.set(1, 1, BLACK);
    p.doc.dirty = true;
    p.save();
    answer(&mut p, Some(0));
    finish_zip_save(&mut p);
    assert!(!p.doc.dirty);
    let saved = || file::decode(&held(&zip, "dunes.bmp")).unwrap();
    assert_eq!(saved(), p.doc.img);
    p.doc.img.set(2, 2, BLACK);
    p.doc.dirty = true;
    p.save();
    assert!(prompt_up(&p).is_none());
    assert!(p.zip_save.running());
    finish_zip_save(&mut p);
    assert!(!p.doc.dirty);
    assert_eq!(saved(), p.doc.img);
}

#[test]
fn a_save_over_a_picture_that_changed_in_its_zip_asks_first_and_again_when_it_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let pic = dir.file("dunes.jxl", b"old");
    let zip = zip_of(dir.path(), "dunes.jxl");
    let mut p = Paint::new(None);
    p.encoder = |_, _, _| Ok(b"new".to_vec().into());
    p.path = Some(pic.clone());
    p.zip_entry = Some((out_of(&zip, &pic), true));
    p.doc.dirty = true;
    p.save();
    finish_zip_save(&mut p);
    assert_eq!(held(&zip, "dunes.jxl"), b"new");

    std::fs::write(&pic, b"their").unwrap();
    std::fs::rename(zip_of(dir.path(), "dunes.jxl"), &zip).unwrap();
    p.doc.dirty = true;
    p.save();
    finish_zip_save(&mut p);
    let said = prompt_text(&p).unwrap();
    assert!(said.starts_with("dunes.jxl has changed on disk"), "{said}");
    assert_eq!(p.prompt.up().unwrap().0.fields.default, 1);
    answer(&mut p, Some(1));
    assert!(p.doc.dirty && !p.zip_save.running());
    assert_eq!(held(&zip, "dunes.jxl"), b"their");

    p.confirm(Then::Quit);
    answer(&mut p, Some(0));
    finish_zip_save(&mut p);
    std::fs::write(&zip, reprisefs::zipwrite::EMPTY_ZIP).unwrap();
    answer(&mut p, Some(0));
    assert!(!finish_zip_save(&mut p).quit);
    let said = prompt_text(&p).unwrap();
    assert!(said.starts_with("dunes.jxl was deleted"), "{said}");
    answer(&mut p, Some(0));
    assert!(finish_zip_save(&mut p).quit);
    assert_eq!(held(&zip, "dunes.jxl"), b"new");
}

#[test]
fn yes_on_the_update_box_says_why_a_zip_cannot_be_written() {
    let (dir, pic) = read_only_picture();
    let zip = dir.file("Photos.zip", "not a zip");
    let mut p = Paint::new(Some(pic.clone()));
    p.zip_entry = Some((out_of(&zip, &pic), false));
    p.doc.dirty = true;
    p.save();
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::Update(None));
    answer(&mut p, Some(0));
    assert!(p.zip_save.running());
    let reply = finish_zip_save(&mut p);
    assert!(!reply.quit);
    assert_eq!(
        prompt_text(&p).as_deref(),
        Some("Cannot update Photos.zip: only a zip compressed folder can be written into.")
    );
    assert!(p.doc.dirty);
    assert_eq!(std::fs::read(&zip).unwrap(), b"not a zip");
}

fn dialog_typed(p: &mut Paint, ctx: &mut Ctx, s: &str) {
    for ch in s.chars() {
        p.event(DIALOG, letter(ch), ctx);
    }
}

const RED: u32 = 0xFFFF_0000;

fn red_with_selection(rect: Rect) -> Paint {
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(8, 6, RED);
    p.doc.sel = Some(doc::Selection { rect, mask: None, float: None });
    p
}

/// Wakes `p` until no effect job runs.
fn land_effects(p: &mut Paint, ctx: &mut Ctx) {
    until("the effect", || {
        p.event(MAIN, Event::Wake, ctx);
        !p.fx.busy()
    });
}

/// Runs the tick after the dialog's fields held still.
fn settle_preview(p: &mut Paint, ctx: &mut Ctx) {
    let e = p.dialog_effect();
    p.effect_tick(e, std::time::Instant::now() + effects::SETTLE);
    land_effects(p, ctx);
}

#[test]
fn an_effect_changes_only_the_selection_and_undoes_in_one_step() {
    let mut ctx = test_ctx();
    let sel = Rect::new(2, 1, 3, 2);
    for row in [menu::row::GRAYSCALE, menu::row::INVERT] {
        let mut p = red_with_selection(sel);
        p.command(menu::title::IMAGE, row, &ctx);
        land_effects(&mut p, &mut ctx);
        for (x, y) in [(0, 0), (1, 1), (5, 1), (2, 3), (7, 5)] {
            assert_eq!(p.doc.img.get(x, y), Some(RED), "({x},{y}) outside stays red");
        }
        for (x, y) in [(2, 1), (4, 2)] {
            assert_ne!(p.doc.img.get(x, y), Some(RED), "({x},{y}) inside changes");
        }
        assert_eq!(p.doc.sel.as_ref().map(|s| s.rect), Some(sel), "still selected");
        p.doc.undo();
        assert_eq!(p.doc.img, Bitmap::new(8, 6, RED), "one undo takes it back");
        assert!(!p.doc.hist.can_undo());
    }
}

#[test]
fn an_effect_with_nothing_selected_changes_the_whole_picture() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(8, 6, RED);
    p.command(menu::title::IMAGE, menu::row::GRAYSCALE, &ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!(p.doc.img, Bitmap::new(8, 6, 0xFF36_3636));
}

#[test]
fn inverts_and_a_flip_are_undone_when_the_steps_may_hold_no_pixels() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(8, 6, WHITE);
    p.doc.img.set(1, 1, RED);
    p.doc.hist = History::with_budget(0);
    let mut had = Vec::new();
    for row in [menu::row::INVERT, menu::row::FLIP, menu::row::INVERT] {
        had.push(p.doc.img.clone());
        p.command(menu::title::IMAGE, row, &ctx);
        if p.dialog.is_some() {
            p.event(DIALOG, key(0xff0d, false), &mut ctx);
        }
        land_effects(&mut p, &mut ctx);
    }
    while let Some(img) = had.pop() {
        assert!(p.doc.undo(), "{} steps are left", had.len() + 1);
        assert_eq!(p.doc.img, img);
    }
}

#[test]
fn a_moved_selection_is_laid_down_before_its_effect() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(8, 6, WHITE);
    p.doc.paste(Bitmap::new(2, 2, RED), (3, 3));
    p.command(menu::title::IMAGE, menu::row::INVERT, &ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(3, 3), Some(0xFF00_FFFF), "the pasted red, inverted");
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE));
    p.doc.undo();
    assert_eq!(p.doc.img.get(3, 3), Some(RED), "the paste stays a step of its own");
}

#[test]
fn an_effect_being_kept_holds_input_and_a_close_until_it_lands() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(8, 6, RED);
    p.command(menu::title::IMAGE, menu::row::SEPIA, &ctx);
    assert!(p.fx.applying);
    let (bar, _) = p.status(&p.lay(&ctx), &ctx).unwrap();
    assert_eq!(bar.panels[0].text, "Applying the effect...");
    p.event(MAIN, key(0x7a, true), &mut ctx);
    p.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(p.prompt.is_empty());
    land_effects(&mut p, &mut ctx);
    assert!(!p.fx.applying && p.doc.hist.can_undo(), "kept as a step, Ctrl+Z dropped");
    assert!(!p.prompt.is_empty(), "the close box pressed meanwhile asks to save");
}

#[test]
fn an_effect_dialog_previews_once_the_fields_settle_and_cancel_takes_it_back() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 2, 2));
    p.command(menu::title::IMAGE, menu::row::BRIGHTNESS, &ctx);
    land_effects(&mut p, &mut ctx);
    set_edit(&mut p.dialog.as_mut().unwrap().1, "brightness", "10");
    dialog_typed(&mut p, &mut ctx, "0");
    assert_eq!(p.doc.img.get(0, 0), Some(RED), "no preview while the fields move");
    settle_preview(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE), "the preview once they settle");
    assert_eq!(p.doc.img.get(2, 0), Some(RED), "outside the selection");
    p.event(DIALOG, key(0xff1b, false), &mut ctx);
    assert!(p.dialog.is_none());
    assert_eq!(p.doc.img, Bitmap::new(8, 6, RED));
    assert!(!p.doc.hist.can_undo() && !p.doc.dirty);
}

#[test]
fn the_preview_box_turns_the_preview_off_and_on_and_ok_still_applies() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 2, 2));
    p.command(menu::title::IMAGE, menu::row::BRIGHTNESS, &ctx);
    land_effects(&mut p, &mut ctx);
    let f = &p.dialog.as_ref().unwrap().1;
    assert_eq!(f.checked(dialogs::PREVIEW), Some(true), "on by default");
    set_edit(&mut p.dialog.as_mut().unwrap().1, "brightness", "10");
    dialog_typed(&mut p, &mut ctx, "0");
    settle_preview(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE));
    p.event(DIALOG, alt('p'), &mut ctx);
    let f = &p.dialog.as_ref().unwrap().1;
    assert_eq!(f.checked(dialogs::PREVIEW), Some(false));
    assert_eq!(p.doc.img, Bitmap::new(8, 6, RED), "off takes the preview back");
    settle_preview(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(RED), "and none runs while off");
    p.event(DIALOG, alt('p'), &mut ctx);
    settle_preview(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE), "on previews again");
    p.event(DIALOG, alt('p'), &mut ctx);
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert!(p.dialog.is_none());
    assert_eq!(p.doc.img.get(0, 0), Some(WHITE), "OK applies with the preview off");
    assert_eq!(p.doc.img.get(2, 0), Some(RED));
    p.command(menu::title::EDIT, menu::row::UNDO, &ctx);
    assert_eq!(p.doc.img, Bitmap::new(8, 6, RED));
    assert!(!p.doc.hist.can_undo());
}

#[test]
fn a_field_without_a_value_shows_the_picture_as_it_was() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 2, 2));
    p.open_dialog(dialogs::Kind::Effect(dialogs::Fx::Hue));
    set_edit(&mut p.dialog.as_mut().unwrap().1, "hue", "12");
    dialog_typed(&mut p, &mut ctx, "0");
    settle_preview(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(0xFF00_FF00));
    set_edit(&mut p.dialog.as_mut().unwrap().1, "hue", "");
    dialog_typed(&mut p, &mut ctx, "-");
    assert_eq!(p.doc.img, Bitmap::new(8, 6, RED));
}

#[test]
fn a_preview_closed_while_it_runs_never_lands() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 2, 2));
    p.open_dialog(dialogs::Kind::Effect(dialogs::Fx::Hue));
    land_effects(&mut p, &mut ctx);
    set_edit(&mut p.dialog.as_mut().unwrap().1, "hue", "120");
    let e = p.dialog_effect();
    p.effect_tick(e, std::time::Instant::now());
    p.effect_changed(e, std::time::Instant::now());
    p.effect_tick(e, std::time::Instant::now() + effects::SETTLE);
    assert!(p.fx.busy());
    p.event(DIALOG, Event::CloseRequest, &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!(p.doc.img.get(0, 0), Some(RED), "the closed preview is dropped");
}

#[test]
fn a_close_pressed_while_a_kept_effect_fails_goes_ahead_then() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(8, 6, RED);
    p.effect_run = |_, _| panic!("the effect broke");
    p.command(menu::title::IMAGE, menu::row::SEPIA, &ctx);
    p.event(MAIN, Event::CloseRequest, &mut ctx);
    let mut quit = false;
    until("the effect", || {
        quit |= p.event(MAIN, Event::Wake, &mut ctx).quit;
        !p.fx.busy()
    });
    assert!(quit, "nothing changed, so the close quits");
    assert!(!p.fx.close && !p.fx.applying);
}

#[test]
fn resize_runs_on_the_worker_and_holds_input_until_it_lands() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(10, 4, WHITE);
    p.open_dialog(dialogs::Kind::Stretch);
    set_edit(&mut p.dialog.as_mut().unwrap().1, "resize-h", "200");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.fx.applying && p.dialog.is_some());
    let (bar, _) = p.status(&p.lay(&ctx), &ctx).unwrap();
    assert_eq!(bar.panels[0].text, "Resizing the picture...");
    land_effects(&mut p, &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (20, 4));
    assert!(p.dialog.is_none() && !p.fx.applying && p.doc.hist.can_undo());

    p.effect_run = |_, _| panic!("the resize broke");
    p.open_dialog(dialogs::Kind::Stretch);
    set_edit(&mut p.dialog.as_mut().unwrap().1, "resize-h", "50");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert_eq!((p.doc.img.w, p.doc.img.h), (20, 4), "a failed resize changes nothing");
    assert_eq!(prompt_text(&p).as_deref(), Some("The resize stopped before it was done."));
}

#[test]
fn a_whole_50_mpx_photo_takes_a_large_blur() {
    let cap = repriseapp::picture::WORK_CAP;
    assert!(effects::fits(Effect::Blur { radius: 20 }, 50_000_000, cap));
    assert!(!effects::fits(Effect::Blur { radius: 20 }, 60_000_000, cap));
}

#[test]
fn a_blur_of_30_mpx_is_refused_on_4_gb() {
    use repriseapp::picture::work_cap;
    let blur = Effect::Blur { radius: 5 };
    assert!(!effects::fits(blur, 30_000_000, work_cap(Some(4 << 30))));
    assert!(effects::fits(blur, 30_000_000, work_cap(Some(16 << 30))));
}

#[test]
fn an_effect_dialogs_ok_is_one_step_and_a_bad_value_is_refused() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 2, 2));
    p.open_dialog(dialogs::Kind::Effect(dialogs::Fx::Hue));
    set_edit(&mut p.dialog.as_mut().unwrap().1, "hue", "400");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    assert!(p.dialog.is_some());
    assert_eq!(
        p.prompt.up().map(|(b, _)| b.fields.text.as_str()),
        Some("Please enter a whole number from -360 to 360.")
    );
    p.prompt.close();
    set_edit(&mut p.dialog.as_mut().unwrap().1, "hue", "120");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert!(p.dialog.is_none());
    assert_eq!(p.doc.img.get(1, 1), Some(0xFF00_FF00), "red turned to green");
    assert_eq!(p.doc.img.get(2, 2), Some(RED));
    p.doc.undo();
    assert_eq!(p.doc.img, Bitmap::new(8, 6, RED));
}

#[test]
fn each_effect_field_shows_the_range_ok_takes_in_its_unit() {
    let labels = |fx| -> Vec<String> {
        (dialogs::effect_form(fx).items.into_iter())
            .filter_map(|i| match i.control {
                form::Control::Label { text, .. } if text.contains(" to ") => Some(text),
                _ => None,
            })
            .collect()
    };
    assert_eq!(labels(Fx::Brightness), ["-100 to 100%", "-100 to 100%"]);
    assert_eq!(labels(Fx::Blur), ["1 to 100 pixels"]);
    assert_eq!(labels(Fx::Sharpen), ["1 to 100 pixels", "0 to 500%"]);
    assert_eq!(labels(Fx::Hue), ["-360 to 360 degrees"]);
}

#[test]
fn a_costly_blur_previews_off_and_still_applies_on_ok() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(2400, 2400, WHITE);
    p.doc.img.fill_rect(Rect::new(0, 0, 1200, 2400), BLACK);
    p.open_dialog(dialogs::Kind::Effect(dialogs::Fx::Blur));
    land_effects(&mut p, &mut ctx);
    set_edit(&mut p.dialog.as_mut().unwrap().1, "radius", "10");
    dialog_typed(&mut p, &mut ctx, "0");
    let f = &p.dialog.as_ref().unwrap().1;
    assert!(f.item(dialogs::PREVIEW_OFF).is_some_and(|i| matches!(
        &i.control,
        form::Control::Label { text, .. } if text == "Too large to preview."
    )));
    assert!(!p.fx.busy());
    assert_eq!(p.doc.img.get(1199, 5), Some(BLACK), "the radius 2 preview is taken back");
    p.event(DIALOG, key(0xff0d, false), &mut ctx);
    land_effects(&mut p, &mut ctx);
    assert!(p.dialog.is_none());
    let edge = p.doc.img.get(1199, 1200).unwrap();
    assert!(edge != BLACK && edge != WHITE, "blurred across the edge: {edge:08x}");
}

#[test]
fn a_paste_landing_under_an_effect_dialog_closes_it_first() {
    let mut ctx = test_ctx();
    let mut p = red_with_selection(Rect::new(0, 0, 4, 4));
    p.doc.img.set(3, 3, WHITE);
    let before = p.doc.img.clone();
    p.open_dialog(dialogs::Kind::Effect(dialogs::Fx::Blur));
    land_effects(&mut p, &mut ctx);
    assert_ne!(p.doc.img, before, "the preview is up");
    let png = file::encode(&Bitmap::new(2, 2, BLACK), &PNG, None).unwrap().bytes;
    p.event(MAIN, Event::PastedImage(png), &mut ctx);
    assert!(p.dialog.is_none());
    p.doc.finish();
    assert_eq!(p.doc.img.get(0, 0), Some(BLACK));
    assert_eq!(p.doc.img.get(3, 3), Some(WHITE), "the preview was taken back");
    assert!(p.doc.dirty, "the paste is a step");
    p.doc.undo();
    assert_eq!(p.doc.img, before);
}

#[test]
fn resize_draws_through_the_chosen_filter() {
    let mut ctx = test_ctx();
    let grey = |p: &Paint| p.doc.img.px.iter().any(|&c| c != WHITE && c != BLACK);
    for (filter, smooth) in [(0, false), (1, true), (2, true), (3, true)] {
        let mut p = Paint::new(None);
        p.doc.img = Bitmap::new(4, 4, WHITE);
        p.doc.img.fill_rect(Rect::new(0, 0, 2, 4), BLACK);
        p.open_dialog(dialogs::Kind::Stretch);
        let f = &mut p.dialog.as_mut().unwrap().1;
        assert_eq!(f.combo_selected("filter"), Some(2), "Bicubic by default");
        f.set_combo("filter", filter);
        set_edit(f, "resize-h", "300");
        p.event(DIALOG, key(0xff0d, false), &mut ctx);
        land_effects(&mut p, &mut ctx);
        assert_eq!((p.doc.img.w, p.doc.img.h), (12, 4));
        assert_eq!(grey(&p), smooth, "filter {filter} draws greys: {smooth}");
    }
}

#[test]
fn the_resize_and_effect_dialogs_are_pinned_in_each_interface() {
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for kind in [
            Kind::Stretch,
            Kind::Effect(Fx::Brightness),
            Kind::Effect(Fx::Blur),
            Kind::Effect(Fx::Sharpen),
            Kind::Effect(Fx::Hue),
        ] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut p = Paint::new(None);
            p.draw(DIALOG, &mut Canvas::new(1, 1), &ctx);
            p.open_dialog(kind);
            let size = p.children(&ctx).into_iter().find(|c| c.id == DIALOG).unwrap().size;
            ctx.size = size;
            for s in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                ctx.at_scale(s, |ctx| p.draw(DIALOG, &mut c, ctx));
                if std::env::var_os("REPRISE_PAINT_PREVIEW").is_some() {
                    let name = format!("paint-{look:?}-{kind:?}-{s}");
                    reprisekit::raster::write_preview(&c, &name);
                }
                let name = match s {
                    1 => format!("{look:?} {kind:?}"),
                    _ => format!("{look:?} {kind:?} @{s}"),
                };
                got.push((name, fnv(&c)));
            }
        }
    }
    reprisekit::check_pins!("dialogs", &got);
}

#[test]
fn every_dialog_fits_its_text() {
    use repriseapp::resizeform::{self, BY_PIXELS, MAX_SIDE};
    let over = reprisekit::interfaces::form_overflows(|_, _, _| {
        let font = textbox::Font { px: textbox::MAX_SIZE, ..textbox::Font::default() };
        let mut by_pixels = dialogs::stretch_form();
        by_pixels.set_check(BY_PIXELS, true);
        resizeform::follow(&mut by_pixels, BY_PIXELS, (MAX_SIDE, MAX_SIDE), MAX_SIDE);
        let mut forms = vec![
            ("fonts".into(), dialogs::fonts_form(std::slice::from_ref(&font.family), &font)),
            ("attributes".into(), dialogs::attributes_form(MAX_SIDE, MAX_SIDE)),
            ("stretch".into(), dialogs::stretch_form()),
            ("stretch by pixels".into(), by_pixels),
            ("flip".into(), dialogs::flip_form()),
        ];
        for fx in [Fx::Brightness, Fx::Blur, Fx::Sharpen, Fx::Hue] {
            let mut f = dialogs::effect_form(fx);
            f.set_text(dialogs::PREVIEW_OFF, &tr!("effect-preview-off"));
            forms.push((format!("{fx:?}"), f));
        }
        forms
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn the_selection_outline_is_black_dots_on_a_white_line_over_a_dark_picture() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for (look, s) in [
        (Interface::Classic, 1),
        (Interface::Classic, 2),
        (Interface::Glass, 1),
        (Interface::Glass, 2),
    ] {
        let (mut p, mut ctx) = fresh();
        ctx.theme = reprisekit::interfaces::theme_for(look);
        p.doc.img = Bitmap::new(120, 80, BLACK);
        // A picture px is a logical px, as at scale 1.
        at_output(&mut p, f64::from(s), &mut ctx);
        p.zoom = Zoom::times(s);
        p.pick_tool(Tool::Select);
        p.sync_ribbon(&ctx, Some(s));
        drag(&mut p, &mut ctx, (10, 10), (60, 40), BTN_LEFT);
        let l = p.lay(&ctx);
        let ring = p.on_window(&l, p.doc.sel.as_ref().unwrap().rect).inset(-1);
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
        ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
        let mut seen = [0; 2];
        let rows = (ring.x..ring.right()).flat_map(|x| [(x, ring.y), (x, ring.bottom() - 1)]);
        let cols = (ring.y..ring.bottom()).flat_map(|y| [(ring.x, y), (ring.right() - 1, y)]);
        for (x, y) in rows.chain(cols) {
            match c.get(x, y) {
                BLACK => seen[0] += 1,
                WHITE => seen[1] += 1,
                v => panic!("({x}, {y}) is {v:08x}, want black or white"),
            }
        }
        let inside = (ring.x + ring.width / 2, ring.y + ring.height / 2);
        assert_eq!(c.get(inside.0, inside.1), BLACK, "{look:?} tints what is selected");
        let third = 2 * (ring.width + ring.height) / 3;
        assert!(
            seen.iter().all(|&n| n > third),
            "black dots and white gaps each fill about half the edge, {look:?} {s}: {seen:?}"
        );
        got.push((format!("{look:?} {s}"), fnv(&c)));
    }
    reprisekit::check_pins!("marquee", &got);
}

#[test]
fn a_slowly_dragged_free_form_path_alternates_black_and_white() {
    reprisekit::pins::fonts();
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(120, 80, BLACK);
    pick(&mut p, &mut ctx, Tool::FreeSelect);
    let l = p.lay(&ctx);
    let a = at(&p, &l, 10, 10);
    p.event(MAIN, press(a.0, a.1, BTN_LEFT), &mut ctx);
    for x in 11..=40 {
        let b = at(&p, &l, x, 10);
        p.event(MAIN, motion(b.0, b.1), &mut ctx);
    }
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    p.draw(MAIN, &mut c, &ctx);
    let row: Vec<u32> = (10..=40)
        .map(|x| {
            let r = p.on_window(&l, Rect::new(x, 10, 1, 1));
            c.get(r.x, r.y)
        })
        .collect();
    let want: Vec<u32> = (0..row.len()).map(|i| [BLACK, WHITE][i % 2]).collect();
    assert_eq!(row, want);
}

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

/// A fraction gets the canvas a whole scale up, as the host does it.
fn at_output(p: &mut Paint, d: f64, ctx: &mut Ctx) {
    p.follow_fraction(MAIN, (d.fract() != 0.0).then_some(d));
    p.follow_scale(MAIN, d.ceil() as i32, ctx);
}

/// A pointer event at logical `at`, the host's fine position first.
fn fine(p: &mut Paint, ctx: &mut Ctx, at: (f64, f64), ev: fn(i32, i32) -> Event) -> Reply {
    p.pointer_at(MAIN, at);
    p.event(MAIN, ev(at.0 as i32, at.1 as i32), ctx)
}

fn click_at(x: i32, y: i32) -> Event {
    press(x, y, BTN_LEFT)
}

fn let_go_at(x: i32, y: i32) -> Event {
    release(x, y, BTN_LEFT)
}

/// In logical px at scale `d`.
fn device_middle((x, y): (i32, i32), d: f64) -> (f64, f64) {
    ((f64::from(x) + 0.5) / d, (f64::from(y) + 0.5) / d)
}

/// The picture px in black within `r`.
fn black_in(p: &Paint, r: Rect) -> Vec<(i32, i32)> {
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| p.doc.img.get(x, y) == Some(BLACK))
        .collect()
}

#[test]
fn the_pencil_lands_on_the_picture_px_under_the_pointer_at_every_scale_and_zoom() {
    for d in SCALES {
        for zoom in [1, 2, 4] {
            for scroll in [(0, 0), (7, 5)] {
                let case = format!("@{d} x{zoom} scrolled {scroll:?}");
                let (mut p, mut ctx) = fresh();
                p.doc.img = Bitmap::new(2000, 1600, WHITE);
                p.kept.grid = false;
                at_output(&mut p, d, &mut ctx);
                p.zoom = Zoom::times(zoom);
                (p.scroll.across.top, p.scroll.down.top) = scroll;
                pick(&mut p, &mut ctx, Tool::Pencil);
                let l = p.lay(&ctx);
                assert_eq!(l.origin, (l.view.x + 4 - scroll.0, l.view.y + 4 - scroll.1));
                let corner =
                    l.map.picture_of(l.map.device((f64::from(l.view.x), f64::from(l.view.y))));
                let (bx, by) = (corner.0.max(0) + 1, corner.1.max(0) + 1);
                let region = Rect::new(bx, by, 30, 20);
                let mut black = Vec::new();
                for (x, y) in [(0, 0), (3, 5), (7, 2), (20, 11)].map(|(x, y)| (bx + x, by + y)) {
                    let r = l.map.device_rect(Rect::new(x, y, 1, 1));
                    for dev in [(r.x, r.y), (r.right() - 1, r.bottom() - 1)] {
                        let at = device_middle(dev, d);
                        fine(&mut p, &mut ctx, at, motion);
                        let (bar, _) = p.status(&l, &ctx).unwrap();
                        assert_eq!(bar.panels[1].text, format!("{x},{y}"), "{case}");
                        fine(&mut p, &mut ctx, at, click_at);
                        fine(&mut p, &mut ctx, at, let_go_at);
                    }
                    black.push((x, y));
                    black.sort_by_key(|&(x, y)| (y, x));
                    assert_eq!(black_in(&p, region), black, "{case}: only ({x},{y})");
                }
                let s = d.ceil() as i32;
                let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
                ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
                let (shown, at) = match d.fract() != 0.0 {
                    true => {
                        let at = p.layer(MAIN).expect("the picture shows in the layer");
                        assert_eq!(at, l.view);
                        let dv = at.scaled_by(d);
                        let mut layer = Canvas::new(dv.width as u32, dv.height as u32);
                        p.draw_layer(MAIN, &mut layer, &ctx);
                        (layer, (dv.x, dv.y))
                    }
                    false => {
                        assert_eq!(p.layer(MAIN), None);
                        let (w, h) = c.device_size();
                        let mut flat = Canvas::new(w, h);
                        flat.pixels = c.pixels.clone();
                        (flat, (0, 0))
                    }
                };
                let r = l.map.device_rect(Rect::new(bx + 3, by + 5, 1, 1));
                let px = |x: i32, y: i32| shown.get(x - at.0, y - at.1) & 0xFF_FFFF;
                assert_eq!(r.width, zoom, "{case}");
                for (x, y) in [(r.x, r.y), (r.right() - 1, r.bottom() - 1)] {
                    assert_eq!(px(x, y), 0, "{case}: ({x},{y}) is the black px");
                }
                for (x, y) in [(r.x - 1, r.y), (r.right(), r.y), (r.x, r.y - 1), (r.x, r.bottom())]
                {
                    assert_eq!(px(x, y), 0xFF_FFFF, "{case}: ({x},{y}) is white round it");
                }
            }
        }
    }
}

#[test]
fn the_pencil_draws_nothing_from_the_device_px_just_past_the_picture() {
    for d in SCALES {
        for zoom in [1, 2] {
            let (mut p, mut ctx) = fresh();
            p.doc.img = Bitmap::new(40, 30, WHITE);
            at_output(&mut p, d, &mut ctx);
            p.zoom = Zoom::times(zoom);
            pick(&mut p, &mut ctx, Tool::Pencil);
            let l = p.lay(&ctx);
            let right = l.map.device_rect(Rect::new(39, 5, 1, 1));
            let below = l.map.device_rect(Rect::new(5, 29, 1, 1));
            for dev in [(right.right(), right.y), (below.x, below.bottom())] {
                let at = device_middle(dev, d);
                fine(&mut p, &mut ctx, at, click_at);
                fine(&mut p, &mut ctx, at, let_go_at);
            }
            assert_eq!(black_in(&p, p.doc.img.bounds()), [], "@{d} x{zoom}");
        }
    }
}

#[test]
fn a_scale_change_keeps_the_picture_px_at_the_views_corner() {
    for from in SCALES {
        for to in SCALES {
            let (mut p, mut ctx) = fresh();
            p.doc.img = Bitmap::new(2000, 1500, WHITE);
            at_output(&mut p, from, &mut ctx);
            (p.scroll.across.top, p.scroll.down.top) = (300, 200);
            let corner = |p: &Paint, ctx: &Ctx| {
                let l = p.lay(ctx);
                l.map.picture_at((f64::from(l.view.x), f64::from(l.view.y)))
            };
            let before = corner(&p, &ctx);
            at_output(&mut p, to, &mut ctx);
            let after = corner(&p, &ctx);
            assert!(
                (after.0 - before.0).abs() <= 1 && (after.1 - before.1).abs() <= 1,
                "{from} to {to}: {before:?} stays at the corner, not {after:?}"
            );
        }
    }
}

#[test]
fn the_layer_key_holds_over_a_hover_and_moves_with_a_stroke_and_the_zoom() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(41, 29, WHITE);
    at_output(&mut p, 1.5, &mut ctx);
    pick(&mut p, &mut ctx, Tool::Pencil);
    let key = |p: &Paint, ctx: &Ctx| p.layer_key(MAIN, ctx).expect("the main window keys it");
    let before = key(&p, &ctx);
    let l = p.lay(&ctx);
    for (x, y) in [(3, 4), (20, 10)] {
        let (x, y) = at(&p, &l, x, y);
        p.event(MAIN, motion(x, y), &mut ctx);
    }
    assert_eq!(key(&p, &ctx), before);
    drag(&mut p, &mut ctx, (3, 4), (20, 10), BTN_LEFT);
    let drawn = key(&p, &ctx);
    assert_ne!(drawn, before);
    p.zoom = Zoom::times(2);
    assert_ne!(key(&p, &ctx), drawn);
}

#[test]
fn at_scale_2_the_sizing_handles_butt_a_picture_of_odd_device_width() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(481, 29, WHITE);
    at_output(&mut p, 2.0, &mut ctx);
    let l = p.lay(&ctx);
    let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, 2);
    ctx.at_scale(2, |ctx| p.draw(MAIN, &mut c, ctx));
    let hilight = ctx.theme.colors.hilight.argb();
    let (w, _) = c.device_size();
    let at = |x: i32, y: i32| c.pixels[(y * w as i32 + x) as usize];
    let pic = l.map.device_rect(p.doc.img.bounds());
    let (right, bottom) = (pic.right(), pic.bottom());
    assert_eq!(at(right, bottom), hilight, "the corner handle's first px");
    assert_eq!(at(right + 5, bottom + 5), hilight, "its last");
    assert_ne!(at(right + 6, bottom + 6), hilight, "2 px a handle px");
    let hit_at = |p: &mut Paint, dx: i32, dy: i32| {
        let at = ((f64::from(dx) + 0.5) / 2.0, (f64::from(dy) + 0.5) / 2.0);
        p.pointer_at(MAIN, at);
        p.handle_at(&l, at.0 as i32, at.1 as i32)
    };
    let corner = Some(sizehandles::Handle::Corner);
    assert_eq!(hit_at(&mut p, right + 7, bottom + 7), corner, "the slop hits");
    assert_eq!(hit_at(&mut p, right + 8, bottom + 8), None, "past the slop");
}

#[test]
fn at_fractional_scales_the_sizing_handles_draw_in_the_layer_on_the_pictures_edges() {
    for d in [1.25, 1.5, 1.75] {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(41, 29, WHITE);
        at_output(&mut p, d, &mut ctx);
        let l = p.lay(&ctx);
        let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Corner);
        p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
        p.event(MAIN, motion(x + 9, y + 6), &mut ctx);
        let s = d.ceil() as i32;
        let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
        ctx.at_scale(s, |ctx| p.draw(MAIN, &mut c, ctx));
        let hilight = ctx.theme.colors.hilight.argb();
        let view = l.view.scaled(s);
        let (w, _) = c.device_size();
        let on_window = (view.y..view.bottom())
            .flat_map(|y| (view.x..view.right()).map(move |x| (x, y)))
            .any(|(x, y)| c.pixels[(y * w as i32 + x) as usize] == hilight);
        assert!(!on_window, "@{d}: no handle on the window's canvas");
        let dv = l.view.scaled_by(d);
        let mut layer = Canvas::new(dv.width as u32, dv.height as u32);
        p.draw_layer(MAIN, &mut layer, &ctx);
        let k = mapping::chrome_scale(d);
        let pic = l.map.device_rect(p.doc.img.bounds());
        let at = |x: i32, y: i32| layer.get(x - dv.x, y - dv.y);
        let (right, bottom) = (pic.right(), pic.bottom());
        assert_eq!(at(right, bottom), hilight, "@{d}: the corner handle's first px");
        assert_eq!(at(right + 3 * k - 1, bottom + 3 * k - 1), hilight, "@{d}: its last");
        assert_ne!(at(right - 1, bottom - 1), hilight, "@{d}: the picture's last px is its own");
        assert_ne!(at(right + 3 * k, bottom + 3 * k), hilight, "@{d}: {k} px a handle px");
        let to =
            l.map.device_rect(Rect::new(0, 0, p.sizing.unwrap().size.0, p.sizing.unwrap().size.1));
        let ring = (to.x - k..to.right() + k)
            .map(|x| at(x, to.y - k))
            .filter(|&v| v == ctx.theme.colors.window_text.argb())
            .count();
        assert!(ring > 0, "@{d}: the drag's outline dots run along its top");
        let mut hit_at = |dx: i32, dy: i32| {
            let at = ((f64::from(dx) + 0.5) / d, (f64::from(dy) + 0.5) / d);
            p.pointer_at(MAIN, at);
            p.handle_at(&l, at.0 as i32, at.1 as i32)
        };
        let corner = Some(sizehandles::Handle::Corner);
        let last = 3 * k - 1;
        assert_eq!(hit_at(right + last, bottom + last), corner, "@{d}: its last px hits");
        assert_eq!(hit_at(right + last + k, bottom + last + k), corner, "@{d}: so does the slop");
        assert_eq!(
            hit_at(right + last + k + 1, bottom + last + k + 1),
            None,
            "@{d}: past the slop nothing does"
        );
    }
}

#[test]
fn at_150_percent_a_paste_lands_on_the_first_picture_px_the_layer_shows() {
    let png = file::encode(&Bitmap::new(2, 2, BLACK), &PNG, None).unwrap().bytes;
    for off in 0..6 {
        let (mut p, mut ctx) = fresh();
        p.doc.img = Bitmap::new(2000, 1500, WHITE);
        at_output(&mut p, 1.5, &mut ctx);
        p.scroll.across.top = 100 + off;
        p.scroll.down.top = 100 + off;
        p.event(MAIN, Event::PastedImage(png.clone()), &mut ctx);
        let l = p.lay(&ctx);
        let dv = l.view.scaled_by(1.5);
        let r = l.map.device_rect(p.doc.sel.as_ref().expect("pasted").rect);
        assert!(r.x <= dv.x && dv.x < r.x + l.map.zoom.p, "{off}: x {} at {}", r.x, dv.x);
        assert!(r.y <= dv.y && dv.y < r.y + l.map.zoom.p, "{off}: y {} at {}", r.y, dv.y);
    }
}

#[test]
fn a_scale_change_drops_a_sizing_drag() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(41, 29, WHITE);
    at_output(&mut p, 1.5, &mut ctx);
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Corner);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    assert!(p.sizing.is_some());
    p.follow_scale(MAIN, 2, &mut ctx);
    assert!(p.sizing.is_some(), "the same 1.5 keeps it");
    at_output(&mut p, 1.75, &mut ctx);
    assert!(p.sizing.is_none());
    assert_eq!((p.doc.img.w, p.doc.img.h), (41, 29));
}

#[test]
fn at_150_percent_the_magnifier_keeps_the_point_in_the_middle() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(800, 600, WHITE);
    at_output(&mut p, 1.5, &mut ctx);
    p.zoom_to(Zoom::times(4), Some((300, 200)), &ctx);
    let l = p.lay(&ctx);
    let mid = (l.view.x + l.view.width / 2, l.view.y + l.view.height / 2);
    let (x, y) = l.map.picture_at((f64::from(mid.0), f64::from(mid.1)));
    assert!((x - 300).abs() <= 1 && (y - 200).abs() <= 1, "{x},{y}");
}

#[test]
fn at_150_percent_a_corner_drag_of_one_picture_px_grows_the_picture_by_one() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    at_output(&mut p, 1.5, &mut ctx);
    let l = p.lay(&ctx);
    let h = p.handles(&l).corner;
    let start = (f64::from(h.x) + 1.25, f64::from(h.y) + 1.25);
    let step = l.map.unit();
    fine(&mut p, &mut ctx, start, click_at);
    let to = (start.0 + step, start.1 + step);
    fine(&mut p, &mut ctx, to, motion);
    fine(&mut p, &mut ctx, to, let_go_at);
    assert_eq!((p.doc.img.w, p.doc.img.h), (41, 31));
}

#[test]
fn every_control_in_every_window_has_a_name() {
    let (mut p, mut ctx) = fresh();
    let mut found = Vec::new();
    let mut check = |p: &mut Paint, what: &str, win: WinId, ctx: &Ctx| {
        let mut tree = Tree::window("Paint", ctx.size);
        Extended::access(p, win, &mut tree, ctx);
        assert!(tree.pushed() > 1, "{what} pushes its controls");
        found.extend(tree.unnamed().into_iter().map(|n| format!("{what}: {n}")));
    };
    check(&mut p, "main", MAIN, &ctx);
    pick(&mut p, &mut ctx, Tool::Text);
    check(&mut p, "main with the text tool", MAIN, &ctx);
    check(&mut p, "fonts", FONTS, &ctx);
    let kinds = [
        Kind::Attributes,
        Kind::Stretch,
        Kind::Flip,
        Kind::Effect(Fx::Brightness),
        Kind::Effect(Fx::Blur),
        Kind::Effect(Fx::Sharpen),
        Kind::Effect(Fx::Hue),
    ];
    for kind in kinds {
        p.open_dialog(kind);
        check(&mut p, &format!("{kind:?}"), DIALOG, &ctx);
    }
    p.open_colors(false, None);
    check(&mut p, "colors", COLORS, &ctx);
    p.about.open(String::new(), "Paint", None);
    check(&mut p, "about", repriseapp::about::ABOUT, &ctx);
    p.open_dialog_files();
    check(&mut p, "open", OPEN, &ctx);
    p.saveas_dialog();
    check(&mut p, "save as", SAVEAS, &ctx);
    p.open_print(&ctx);
    let printing = p.printing.children(&ctx);
    assert!(!printing.is_empty());
    for c in printing {
        check(&mut p, "printing", c.id, &ctx);
    }
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn under_glass_the_ribbon_stands_in_for_the_menu_bar_tool_box_and_colour_box() {
    let (p, mut ctx) = fresh();
    let classic = p.lay(&ctx);
    assert_eq!(classic.ribbon, None);
    assert_eq!(classic.tools.width, toolbox::width(1));
    ctx = glass_ctx(view::INITIAL_SIZE);
    let l = p.lay(&ctx);
    let r = l.ribbon.expect("Glass shows the ribbon");
    assert_eq!((l.tools.width, l.colors.height), (0, 0));
    assert_eq!((l.view.x, l.view.y), (0, r.bottom()));
    let status = l.status.unwrap();
    assert_eq!(l.view.bottom(), status.y - l.bars.hbar.map_or(0, |b| b.height));
}

#[test]
fn the_ribbon_picks_tools_colours_and_the_size() {
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Line);
    let l = ribbon_layout(&p, &ctx);
    assert!(l.groups.iter().all(|g| !g.folded), "1200 px holds every group");

    click_command(&mut p, &mut ctx, &tr!("ribbon-size"), Piece::Main);
    assert!(p.ribbon.menu_open());
    let rows = p.ribbon.menu_rows().unwrap();
    assert_eq!(rows.len(), view::WIDTHS.len());
    let width = view::WIDTHS.iter().position(|&w| w == p.doc.opts.width);
    let ticked = rows.iter().position(|r| matches!(r, MenuItem::Entry { checked: true, .. }));
    assert_eq!(ticked, width);
    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    p.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    p.event(MAIN, key(keysym::RETURN, false), &mut ctx);
    assert!(!p.ribbon.menu_open());
    assert_ne!(p.doc.opts.width, view::WIDTHS[0]);

    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    let blue = art::PALETTE.iter().position(|(_, n)| n() == "Blue").unwrap();
    click_command(&mut p, &mut ctx, &tr!("ribbon-color-2"), Piece::Main);
    click_command(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    assert_eq!(p.doc.secondary, 0xFFFF_0000, "with Color 2 picked a swatch sets it");
    click_command(&mut p, &mut ctx, &tr!("ribbon-color-1"), Piece::Main);
    click_command(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(blue));
    assert_eq!(p.doc.primary, 0xFF00_00FF);
    let t = command_target(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    let r = p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap();
    click(&mut p, &mut ctx, centre(r), BTN_RIGHT);
    assert_eq!(p.doc.secondary, 0xFFFF_0000, "a right click sets the second colour");
    assert_eq!(p.doc.primary, 0xFF00_00FF);
}

#[test]
fn the_ribbons_cut_copy_and_paste_act_on_the_text_of_the_text_box() {
    reprisekit::pins::fonts();
    let mut ctx = glass_ctx((1200, 600));
    let mut p = typing(&mut ctx, view::ACTUAL);
    let live = |p: &Paint| {
        [menu::row::CUT, menu::row::COPY].map(|r| {
            matches!(p.bar.menus[menu::title::EDIT][r], MenuItem::Entry { enabled: true, .. })
        })
    };
    assert_eq!(live(&p), [false, false]);
    for (label, left) in [(tr!("menu-copy"), "Hi"), (tr!("menu-cut"), "")] {
        p.event(MAIN, ctrl(0x61, false), &mut ctx);
        assert_eq!(live(&p), [true, true], "{label}");
        let label = label.replace('&', "");
        let t = command_target(&mut p, &mut ctx, &label, Piece::Main);
        let (x, y) = centre(p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap());
        let replies =
            [press(x, y, BTN_LEFT), release(x, y, BTN_LEFT)].map(|ev| p.event(MAIN, ev, &mut ctx));
        let copied: Vec<String> = replies.into_iter().filter_map(|r| r.copy).collect();
        assert_eq!((copied, p.text.edit.text()), (vec!["Hi".to_string()], left.to_string()));
        assert!(p.doc.text_box.is_some());
    }
    assert_eq!(live(&p), [false, false]);

    repriseapp::fake_clipboard(|c| (c.text, c.image) = (true, true));
    let paste = tr!("menu-paste").replace('&', "");
    let t = command_target(&mut p, &mut ctx, &paste, Piece::Main);
    let (x, y) = centre(p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap());
    p.event(MAIN, motion(x, y), &mut ctx);
    p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    let reply = p.event(MAIN, release(x, y, BTN_LEFT), &mut ctx);
    repriseapp::fake_clipboard(|c| (c.text, c.image) = (false, false));
    assert!(reply.paste && !reply.paste_image && p.doc.text_box.is_some());
}

#[test]
fn ctrl_z_undoes_after_escape_closes_a_ribbon_list_and_from_a_focused_button() {
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    let mut undoes = |p: &mut Paint, reach: &dyn Fn(&mut Paint, &mut Ctx)| {
        pick(p, &mut ctx, Tool::Pencil);
        drag(p, &mut ctx, (10, 10), (60, 10), BTN_LEFT);
        assert!(p.doc.hist.can_undo());
        reach(p, &mut ctx);
        p.event(MAIN, key(0x7a, true), &mut ctx);
        assert!(!p.ribbon.active());
        !p.doc.hist.can_undo()
    };
    assert!(undoes(&mut p, &|p, ctx| {
        click_command(p, ctx, &tr!("ribbon-select"), Piece::Main);
        assert!(p.ribbon.menu_open());
        p.event(MAIN, key(keysym::ESCAPE, false), ctx);
    }));
    assert!(undoes(&mut p, &|p, ctx| {
        p.event(MAIN, key(keysym::F10, false), ctx);
        p.event(MAIN, key(keysym::RIGHT, false), ctx);
        assert!(p.ribbon.active(), "the keyboard is on the ribbon");
    }));
}

#[test]
fn key_tips_reach_a_tool_and_the_view_tab_s_zoom() {
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    p.event(MAIN, key(keysym::F10, false), &mut ctx);
    typed(&mut p, &mut ctx, "hb");
    assert_eq!(p.tool, Tool::Brush);
    assert!(!p.ribbon.active(), "a command's tip lets the keyboard go");

    let zoom = p.zoom;
    p.event(MAIN, alt('v'), &mut ctx);
    typed(&mut p, &mut ctx, "i");
    assert!(p.zoom > zoom);
}

#[test]
fn ctrl_f1_minimizes_the_ribbon_and_the_view_grows_into_its_panel() {
    let mut ctx = glass_ctx(view::INITIAL_SIZE);
    let mut p = Paint::new(None);
    p.sync_ribbon(&ctx, Some(1));
    let before = p.lay(&ctx).view;
    p.event(MAIN, key(keysym::F1, true), &mut ctx);
    assert!(p.ribbon.minimized);
    let after = p.lay(&ctx).view;
    assert!(after.y < before.y && after.height > before.height);
    let tab = ribbon_layout(&p, &ctx).tabs[0];
    click(&mut p, &mut ctx, centre(tab), BTN_LEFT);
    assert!(p.ribbon.drawer.is_some());
    p.event(MAIN, key(keysym::F1, true), &mut ctx);
    assert!(!p.ribbon.minimized);
    assert_eq!(p.lay(&ctx).view, before);
}

#[test]
fn a_drag_from_the_picture_up_over_the_ribbon_keeps_following() {
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Line);
    let l = p.lay(&ctx);
    let a = at(&p, &l, 40, 10);
    p.event(MAIN, press(a.0, a.1, BTN_LEFT), &mut ctx);
    let over = centre(ribbon_layout(&p, &ctx).groups[0].bounds);
    p.event(MAIN, motion(over.0, over.1), &mut ctx);
    assert_eq!(p.ribbon.hot, None);
    p.event(MAIN, release(over.0, over.1, BTN_LEFT), &mut ctx);
    let top = (0..p.doc.img.w).any(|x| p.doc.img.get(x, 0) == Some(p.doc.primary));
    assert!(top, "the line runs up to the picture's top edge");
}

#[test]
fn a_swatch_recolours_the_open_text_box_and_a_double_click_edits_it() {
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (120, 60), BTN_LEFT);
    assert!(p.doc.text_box.is_some());
    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    click_command(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    assert!(p.doc.text_box.is_some());
    assert_eq!(p.doc.primary, 0xFFFF_0000);
    click_command(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    assert!(p.edit_colors.is_some());
}

#[test]
fn a_double_click_on_a_swatch_in_a_drawer_picks_it_paints_nothing_and_opens_no_dialog() {
    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    let mut ctx = glass_ctx((1200, 600));
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(1100, 500, WHITE);
    p.event(MAIN, key(keysym::F1, true), &mut ctx);
    assert!(p.ribbon.minimized);
    let before = p.doc.img.clone();
    let t = command_target(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    let at = centre(p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap());
    assert!(p.lay(&ctx).view.contains(at.0, at.1), "Red lies over the picture");
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert_eq!(p.doc.primary, 0xFFFF_0000);
    assert!(p.ribbon.drawer.is_none());
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert!(p.edit_colors.is_none());
    assert!(p.doc.img == before, "the second press is swallowed");
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert!(p.doc.img != before, "a later press there paints");
}

#[test]
fn after_a_swatch_pick_in_a_drawer_typing_reaches_the_text_box() {
    let mut ctx = glass_ctx((420, 480));
    let mut p = Paint::new(None);
    pick(&mut p, &mut ctx, Tool::Text);
    drag(&mut p, &mut ctx, (10, 10), (120, 60), BTN_LEFT);
    let red = art::PALETTE.iter().position(|(_, n)| n() == "Red").unwrap();
    let t = command_target(&mut p, &mut ctx, &tr!("ribbon-colors"), Piece::Swatch(red));
    assert!(p.ribbon.drawer.is_some(), "Colors folds at 420 px");
    let r = p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap();
    click(&mut p, &mut ctx, centre(r), BTN_LEFT);
    assert_eq!(p.doc.primary, 0xFFFF_0000);
    assert!(p.ribbon.drawer.is_none() && p.ribbon.pressed.is_none());
    typed(&mut p, &mut ctx, "Hi");
    assert!(p.doc.text_box.is_some());
    assert_eq!(p.text.edit.text(), "Hi");
}

#[test]
fn a_quick_second_press_on_the_picture_after_one_that_closed_a_drawer_paints() {
    let mut ctx = glass_ctx((420, 480));
    let mut p = Paint::new(None);
    p.doc.img = Bitmap::new(400, 300, WHITE);
    pick(&mut p, &mut ctx, Tool::Pencil);
    let before = p.doc.img.clone();
    let l = ribbon_layout(&p, &ctx);
    let folded = (l.groups.iter()).rposition(|g| g.folded).unwrap();
    click(&mut p, &mut ctx, centre(l.groups[folded].bounds), BTN_LEFT);
    let drawer = p.ribbon.drawer.as_ref().expect("a folded group opens").rect;
    let a = at(&p, &p.lay(&ctx), 300, 250);
    assert!(!drawer.contains(a.0, a.1));
    click(&mut p, &mut ctx, a, BTN_LEFT);
    assert!(p.ribbon.drawer.is_none() && p.doc.img == before, "the first only closes");
    click(&mut p, &mut ctx, a, BTN_LEFT);
    assert!(p.doc.img != before, "the second paints");
}

#[test]
fn a_double_click_on_a_tool_in_a_drawer_paints_nothing() {
    let mut ctx = glass_ctx((420, 480));
    let mut p = Paint::new(None);
    let before = p.doc.img.clone();
    let t = command_target(&mut p, &mut ctx, &view::tool_name(Tool::Pencil), Piece::Main);
    let at = centre(p.ribbon.target_rect(&ribbon_layout(&p, &ctx), t).unwrap());
    assert!(p.ribbon.drawer.is_some(), "Tools folds at 420 px");
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert!(p.ribbon.drawer.is_none());
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert!(p.doc.img == before, "the second press is swallowed");
    click(&mut p, &mut ctx, at, BTN_LEFT);
    assert!(p.doc.img != before, "a later press there paints");
}

#[test]
fn a_picture_dropped_on_the_window_opens_after_save_changes() {
    let dir = tempfile::tempdir().unwrap();
    let dropped = dir.path().join("dropped.png");
    file::save(&Bitmap::new(3, 3, BLACK), &dropped, &PNG).unwrap();
    let (mut p, mut ctx) = fresh();
    let enter = Event::DragEnter {
        x: 100,
        y: 100,
        offered: repriseapp::Offered { files: true, link: false, text: true },
        source: repriseapp::Actions::ALL,
        action: None,
        own: false,
    };
    let reply = p.event(MAIN, enter, &mut ctx);
    assert!(matches!(reply.drag_accept, Some(Some(_))));
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    let drop = Event::DragDrop {
        x: 100,
        y: 100,
        data: repriseapp::Dropped::Files(vec![dropped.clone()]),
        action: repriseapp::DragAction::Copy,
        source: repriseapp::Actions::ALL,
        drop: repriseapp::DropId(1),
    };
    p.bar.open = Some(0);
    p.event(MAIN, drop, &mut ctx);
    assert_eq!(p.bar.open, None);
    assert_eq!(prompt_up(&p).unwrap().0, Prompt::SaveChanges(Then::Pick(dropped.clone())));
    answer(&mut p, Some(1));
    assert_eq!(p.path.as_deref(), Some(dropped.as_path()), "No opens the drop");
    assert_eq!((p.doc.img.w, p.doc.img.h), (3, 3));
}

#[test]
fn a_web_pages_picture_floats_out_of_reprise_decode_alone_and_its_link_opens_no_file() {
    use repriseapp::{Actions, DragAction, DropId, DropKind, Dropped, Offered, Uri};
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut p = with_fake_helper(dir.path(), SENDS_2X1);
    let enter = Event::DragEnter {
        x: 100,
        y: 100,
        offered: Offered { files: true, link: true, text: true },
        source: Actions::ALL,
        action: None,
        own: false,
    };
    for ev in [enter, Event::DragFiles { paths: Vec::new() }] {
        let taken = p.event(MAIN, ev, &mut ctx).drag_accept.flatten();
        assert_eq!(taken.expect("taken").kind, DropKind::Picture);
    }
    let drop = |p: &mut Paint, ctx: &mut Ctx, item| {
        let (action, source) = (DragAction::Ask, Actions::ALL);
        let data = Dropped::Uris(vec![item]);
        let ev = Event::DragDrop { x: 100, y: 100, data, action, source, drop: DropId(1) };
        p.event(MAIN, ev, ctx).answer_drop
    };
    let png = file::encode(&Bitmap::new(5, 4, BLACK), &PNG, None).unwrap().bytes;
    let own = dir.path().file("own.png", &png);
    let picture = Uri::Picture { name: "a.png".into(), bytes: png.into() };
    assert_eq!(drop(&mut p, &mut ctx, picture), Some(Some(DragAction::Copy)));
    until("the picture comes", || {
        p.event(MAIN, Event::Wake, &mut ctx);
        p.loading.is_none()
    });
    assert!(p.prompt.is_empty(), "{:?}", prompt_text(&p));
    assert_eq!(p.doc.sel.as_ref().map(|s| s.rect), Some(Rect::new(0, 0, 2, 1)));
    let page = Uri::Url { url: "https://example.org/a.svg".into(), title: None };
    for item in [page, Uri::File(own)] {
        assert_eq!(drop(&mut p, &mut ctx, item.clone()), Some(None), "{item:?}");
        assert_eq!(prompt_text(&p), Some(tr!("unreadable")), "{item:?}");
        p.prompt.close();
    }
}

#[test]
fn a_photo_fits_the_window_and_zooms_on_from_there_by_the_steps() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(2400, 1800, WHITE);
    let bars = |p: &Paint, ctx: &Ctx| {
        let l = p.lay(ctx);
        l.bars.bar.is_some() || l.bars.hbar.is_some()
    };
    assert!(bars(&p, &ctx));
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    p.draw(MAIN, &mut c, &ctx);
    assert_eq!(c.take_across(), [p.lay(&ctx).bars.hbar.expect("a bar")]);
    p.event(MAIN, key(0x31, true), &mut ctx);
    assert!(!bars(&p, &ctx), "Ctrl+1 shows the whole picture");
    let fit = p.zoom;
    p.zoom = Zoom::over(fit.q - 1);
    assert!(bars(&p, &ctx), "the next larger zoom does not fit");
    p.zoom = fit;
    let l = p.lay(&ctx);
    let (bar, _) = p.status(&l, &ctx).unwrap();
    let shown = &bar.panels.last().unwrap().text;
    assert_eq!(*shown, format!("{}%", fit.percent()));
    p.zoom_in(&ctx);
    assert!(p.zoom > fit && view::ZOOMS.contains(&p.zoom));
    p.zoom = fit;
    p.zoom_out(&ctx);
    assert!(p.zoom < fit && view::ZOOMS.contains(&p.zoom));

    p.doc.img = Bitmap::new(20, 10, WHITE);
    p.event(MAIN, key(0x31, true), &mut ctx);
    assert_eq!(p.zoom, view::ACTUAL, "a small picture stays at 100%");
}

#[test]
fn below_100_percent_a_device_px_is_the_mean_of_the_picture_px_in_it() {
    for d in [1.0, 1.5] {
        let (mut p, mut ctx) = fresh();
        let mut img = Bitmap::new(41, 30, WHITE);
        for y in 0..30 {
            for x in (y % 2..20).step_by(2) {
                img.set(x, y, BLACK);
            }
        }
        p.doc.img = img;
        at_output(&mut p, d, &mut ctx);
        p.zoom = Zoom::over(2);
        let m = p.lay(&ctx).map;
        let r = m.device_rect(p.doc.img.bounds());
        assert_eq!((r.width, r.height), (21, 15), "the odd column shows too");
        let mut c = Canvas::new(30, 20);
        let at_corner = crate::mapping::Map { origin: (0, 0), ..m };
        p.draw_px_smaller(&mut c, &at_corner, Rect::new(0, 0, 21, 15), &ctx);
        assert_eq!(c.get(3, 3), 0xFF80_8080, "half black, half white");
        assert_eq!((c.get(12, 3), c.get(20, 14)), (WHITE, WHITE));
        assert_eq!(c.get(21, 3), 0, "nothing past the picture");
    }
}

#[test]
fn a_drag_past_the_far_corner_below_100_percent_selects_the_whole_picture() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(400, 301, WHITE);
    p.zoom = Zoom::over(3);
    pick(&mut p, &mut ctx, Tool::Select);
    let r = p.on_window(&p.lay(&ctx), p.doc.img.bounds());
    p.event(MAIN, press(r.x, r.y, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(r.right() + 9, r.bottom() + 9), &mut ctx);
    p.event(MAIN, release(r.right() + 9, r.bottom() + 9, BTN_LEFT), &mut ctx);
    let sel = p.doc.sel.as_ref().map(|s| s.rect);
    assert_eq!(sel, Some(Rect::new(0, 0, 400, 301)));
}

#[test]
fn a_box_dragged_out_below_100_percent_holds_every_px_of_its_corners_cells() {
    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(400, 300, WHITE);
    p.zoom = Zoom::over(10);
    let o = p.on_window(&p.lay(&ctx), p.doc.img.bounds());
    let (near, far) = ((o.x + 2, o.y + 3), (o.x + 6, o.y + 5));
    let want = Rect::new(20, 30, 50, 30);
    for (tool, from, to) in
        [(Tool::Select, near, far), (Tool::Select, far, near), (Tool::Text, near, far)]
    {
        pick(&mut p, &mut ctx, tool);
        p.event(MAIN, press(from.0, from.1, BTN_LEFT), &mut ctx);
        p.event(MAIN, motion(to.0, to.1), &mut ctx);
        assert_eq!(p.doc.dragged_box(), Some(want), "{tool:?}");
        p.event(MAIN, release(to.0, to.1, BTN_LEFT), &mut ctx);
        let got = match tool {
            Tool::Text => p.doc.text_box,
            _ => p.doc.sel.as_ref().map(|s| s.rect),
        };
        assert_eq!(got, Some(want), "{tool:?}");
        p.doc.sel = None;
    }
}

#[test]
fn a_pencil_dot_shows_at_every_zoom_below_100_percent() {
    let mut ctx = test_ctx();
    for zoom in view::ZOOMS.into_iter().filter(|z| z.q > 1) {
        let mut p = Paint::new(None);
        p.doc.img = Bitmap::new(400, 300, WHITE);
        p.zoom = zoom;
        pick(&mut p, &mut ctx, Tool::Pencil);
        let o = p.on_window(&p.lay(&ctx), p.doc.img.bounds());
        p.event(MAIN, press(o.x + 4, o.y + 3, BTN_LEFT), &mut ctx);
        p.event(MAIN, release(o.x + 4, o.y + 3, BTN_LEFT), &mut ctx);
        let m = crate::mapping::Map { origin: (0, 0), ..p.lay(&ctx).map };
        let mut c = Canvas::new(8, 8);
        p.draw_px_smaller(&mut c, &m, Rect::new(0, 0, 8, 8), &ctx);
        assert_ne!(c.get(4, 3), WHITE, "{zoom:?}");
        assert_eq!(c.get(5, 3), WHITE, "{zoom:?}");
    }
}

/// An 8x4 JPEG taken 1965:05:01 10:20:30 that shows turned to 4x8, stating its coded size.
fn dated_jpeg() -> Vec<u8> {
    jpeg_with(dated_tiff(None))
}

/// `note` is a MakerNote. IFD0's link to IFD1 lies at 34.
fn dated_tiff(note: Option<&[u8]>) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        [&tag.to_be_bytes()[..], &kind.to_be_bytes(), &count.to_be_bytes(), &value].concat()
    };
    let date = 80 + 12 * u32::from(note.is_some());
    let note_entry = |n: &[u8]| entry(0x927c, 7, n.len() as u32, (date + 20).to_be_bytes());
    [
        b"MM\0*\0\0\0\x08\0\x02".to_vec(),
        entry(0x112, 3, 1, [0, 6, 0, 0]),
        entry(0x8769, 4, 1, 38u32.to_be_bytes()),
        vec![0, 0, 0, 0, 0, 3 + u8::from(note.is_some())],
        entry(0x9003, 2, 20, date.to_be_bytes()),
        note.map(note_entry).unwrap_or_default(),
        entry(0xa002, 3, 1, [0, 8, 0, 0]),
        entry(0xa003, 3, 1, [0, 4, 0, 0]),
        b"\0\0\0\x001965:05:01 10:20:30\0".to_vec(),
        note.unwrap_or_default().to_vec(),
    ]
    .concat()
}

/// 8x4.
fn jpeg_with(tiff: Vec<u8>) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut bytes = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
    enc.set_exif_metadata(tiff).unwrap();
    enc.write_image(&[200; 96], 8, 4, image::ExtendedColorType::Rgb8).unwrap();
    bytes
}

/// The facing, the date taken and the size the Exif of the file at `path` states.
fn stated(path: &Path) -> Option<(u16, Option<i64>, (u8, u8))> {
    let bytes = std::fs::read(path).unwrap();
    let tiff = reprisefs::exif::tiff_of(&bytes)?;
    Some((
        reprisefs::orient::exif_facing(&tiff)?.exif(),
        reprisefs::orient::exif_taken(&tiff),
        (tiff[61], tiff[73]),
    ))
}

#[test]
fn a_photo_cropped_and_saved_keeps_its_date_taken_upright_at_its_new_size() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.file("photo.jpg", dated_jpeg());
    let taken = stated(&path).unwrap().1;
    assert!(taken.is_some());
    let mut p = Paint::new(Some(path.clone()));
    assert_eq!((p.doc.img.w, p.doc.img.h), (4, 8), "shown turned by its tag");
    p.doc.sel =
        Some(crate::doc::Selection { rect: Rect::new(0, 0, 4, 5), mask: None, float: None });
    p.doc.crop();
    p.save();
    assert!(prompt_text(&p).is_none());
    let want = Some((1, taken, (4, 5)));
    assert_eq!(stated(&path), want, "Save");
    let back = file::load(&path).unwrap();
    assert_eq!((back.w, back.h), (4, 5), "not turned again");

    for (filter, name) in [(1, "copy.jpg"), (0, "copy.png")] {
        p.saveas_dialog();
        p.saveas.as_mut().unwrap().0.set_filter(filter);
        p.saveas_driven(Driven::Picked(dir.path().join(name)));
        assert_eq!(stated(&dir.path().join(name)), want, "Save As {name}");
    }
    p.confirm(Then::New);
    p.saveas_dialog();
    p.saveas_driven(Driven::Picked(dir.path().join("new.png")));
    assert_eq!(stated(&dir.path().join("new.png")), None, "a new picture");
}

#[test]
fn a_cropped_photo_s_exif_holds_nothing_of_the_picture_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let old = [&[0xff, 0xd8, 0xff][..], &[0xab; 60]].concat();
    let mut tiff = dated_tiff(Some(&[&b"Camera\0"[..], &old].concat()));
    let ifd1 = tiff.len() as u32;
    tiff[34..38].copy_from_slice(&ifd1.to_be_bytes());
    tiff.extend(b"\0\x02\x02\x01\0\x04\0\0\0\x01");
    tiff.extend((ifd1 + 30).to_be_bytes());
    tiff.extend(b"\x02\x02\0\x04\0\0\0\x01");
    tiff.extend((old.len() as u32).to_be_bytes());
    tiff.extend([0; 4]);
    tiff.extend(&old);
    std::fs::write(&path, jpeg_with(tiff)).unwrap();
    let mut p = Paint::new(Some(path.clone()));
    p.doc.sel =
        Some(crate::doc::Selection { rect: Rect::new(0, 0, 4, 5), mask: None, float: None });
    p.doc.crop();
    p.save();
    let saved = std::fs::read(&path).unwrap();
    let kept = reprisefs::exif::tiff_of(&saved).unwrap();
    assert!(reprisefs::orient::exif_taken(&kept).is_some());
    assert_eq!(stated(&path).unwrap().2, (4, 5));
    assert!(!kept.windows(3).any(|w| w == [0xff, 0xd8, 0xff]));
    assert!(!kept.contains(&0xab));
}

#[test]
fn a_recovered_photo_still_has_its_date_taken() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.file("photo.jpg", dated_jpeg());
    let taken = stated(&path).unwrap().1;
    let mut p = Paint::new(Some(path));
    p.rescue_dir = Some(dir.path().join("recovery"));
    p.doc.dirty = true;
    p.emergency();
    let kept = recovery_files(&dir.path().join("recovery")).remove(0);
    let mut next = Paint::new(None);
    next.recovered_answered(kept, Some(0));
    next.saveas_dialog();
    next.saveas.as_mut().unwrap().0.set_filter(1);
    next.saveas_driven(Driven::Picked(dir.path().join("again.jpg")));
    let again = stated(&dir.path().join("again.jpg"));
    assert_eq!(again, Some((1, taken, (4, 8))));
}

#[test]
fn a_photo_whose_exif_is_lost_says_so_before_a_save_over_it_and_after_one_beside_it() {
    use image::ImageEncoder as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    for tiff in [&b"MM\0*\xff\xff\xff\xff"[..], b"MM\0*\0\0\0\x08\xff\xff", b"II"] {
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut bytes);
        enc.set_exif_metadata(tiff.to_vec()).unwrap();
        enc.write_image(&[9; 12], 2, 2, image::ExtendedColorType::Rgb8).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let (copy, bmp) = (dir.path().join("copy.png"), dir.path().join("copy.bmp"));
        let _ = (std::fs::remove_file(&copy), std::fs::remove_file(&bmp));
        let mut p = Paint::new(Some(path.clone()));
        p.saveas_dialog();
        p.saveas_driven(Driven::Picked(bmp.clone()));
        assert_eq!(prompt_text(&p), None, "a BMP never has any");
        assert!(bmp.exists());
        let mut p = Paint::new(Some(path.clone()));
        p.doc.dirty = true;
        p.confirm(Then::Quit);
        answer(&mut p, Some(0));
        assert!(prompt_text(&p).unwrap().contains("Its Exif is dropped."));
        let mut p = Paint::new(Some(path.clone()));
        p.saveas_dialog();
        p.saveas_driven(Driven::Picked(copy.clone()));
        let said = "Paint saved the picture without its Exif, such as the date taken and the \
                    camera, which cannot be read.";
        assert_eq!(prompt_text(&p).as_deref(), Some(said));
        assert!(copy.exists());
        p.prompt.close();
        p.doc.dirty = true;
        p.save();
        assert_eq!(prompt_text(&p), None, "said once");

        let mut p = Paint::new(Some(path.clone()));
        p.doc.dirty = true;
        p.save();
        assert!(prompt_text(&p).unwrap().contains("Its Exif is dropped."));
        answer(&mut p, Some(0));
        assert!(!p.doc.dirty);
        assert_eq!(stated(&path), None);
        assert_eq!(file::load(&path).unwrap().w, 2);
    }

    let how = Still::Png(reprisefs::stillfile::PngLevel::Fast);
    let png = file::encode(&Bitmap::new(8, 4, WHITE), &how, None).unwrap().bytes;
    let mut large = dated_tiff(Some(&[b'x'; 70_000]));
    // UserComment, as no copy takes a MakerNote.
    large[52..54].copy_from_slice(&0x9286u16.to_be_bytes());
    dir.file("large.png", reprisefs::exif::with_exif(&png, &how, &large).unwrap());
    let comment = b"\xff\xfe\0\x0dby the gate";
    dir.file("web.jpg", reprisefs::orient::with_segment(&dated_jpeg(), comment).unwrap());
    let too_large = "Paint saved the picture without its Exif, such as the date taken and the \
                     camera, which is too large for a JPEG.";
    for (from, name, said) in [
        ("large.png", "large.jpg", Some(too_large)),
        ("large.png", "again.png", None),
        ("web.jpg", "web.jxl", None),
    ] {
        let mut p = Paint::new(Some(dir.path().join(from)));
        if name.ends_with(".jxl") {
            p.encoder = |_, _, _| Ok(b"\xff\x0a".to_vec().into());
        }
        p.saveas_dialog();
        p.saveas_driven(Driven::Picked(dir.path().join(name)));
        assert_eq!(prompt_text(&p).as_deref(), said, "{name}");
        assert_eq!(stated(&dir.path().join(name)).is_none(), said.is_some(), "{name}");
    }
}

#[test]
fn a_saved_photo_keeps_its_title_and_other_text_goes_only_with_a_word() {
    let packet = "http://ns.adobe.com/xap/1.0/\0<rdf:RDF xmlns:rdf=\
         'http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:dc=\
         'http://purl.org/dc/elements/1.1/' xmlns:my='http://example.org/' dc:title='Kapu' \
         my:Place='yard'/></rdf:RDF>";
    let len = (packet.len() as u16 + 2).to_be_bytes();
    let segment = [&[0xff, 0xe1], &len[..], packet.as_bytes()].concat();
    let photo = reprisefs::orient::with_segment(&dated_jpeg(), &segment).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.file("photo.jpg", &photo);
    let holds = |path: &Path, what: &[u8]| {
        let bytes = std::fs::read(path).unwrap();
        bytes.windows(what.len()).any(|w| w == what)
    };
    let mut p = Paint::new(Some(path.clone()));
    p.doc.dirty = true;
    p.save();
    let asked = prompt_text(&p).unwrap();
    assert!(asked.contains("about the picture. Some of its text is dropped.\n"), "{asked}");
    answer(&mut p, Some(1));
    assert!(p.doc.dirty && std::fs::read(&path).unwrap() == photo, "No");

    p.confirm(Then::New);
    answer(&mut p, Some(0));
    assert!(p.doc.dirty, "asked again on the way to a new picture");
    answer(&mut p, Some(0));
    assert!(p.path.is_none(), "the new picture came after the save");
    assert!(holds(&path, b"Kapu") && !holds(&path, b"yard"));

    let mut p = Paint::new(Some(path.clone()));
    p.doc.dirty = true;
    p.save();
    assert!(prompt_text(&p).is_none() && !p.doc.dirty, "nothing left to lose");
    p.saveas_dialog();
    p.saveas_driven(Driven::Picked(dir.path().join("copy.png")));
    assert!(holds(&dir.path().join("copy.png"), b"Kapu"));
    assert_eq!(prompt_text(&p), None);

    std::fs::write(&path, &photo).unwrap();
    let some = Some("Paint saved the picture without some of its text.");
    for (name, said) in [("beside.jpg", some), ("beside.png", some), ("beside.bmp", None)] {
        let mut p = Paint::new(Some(path.clone()));
        p.saveas_dialog();
        p.saveas_driven(Driven::Picked(dir.path().join(name)));
        assert_eq!(prompt_text(&p).as_deref(), said, "{name}");
    }
}

fn rgb_profile() -> Vec<u8> {
    let mut icc: Vec<u8> = (0..600).map(|i| (i % 253) as u8).collect();
    icc[..4].copy_from_slice(&600u32.to_be_bytes());
    icc[16..20].copy_from_slice(b"RGB ");
    icc[36..40].copy_from_slice(b"acsp");
    icc
}

#[test]
fn a_picture_keeps_its_color_profile_and_resolution_when_drawn_on_saved_and_recovered() {
    use reprisefs::stillfile::{Pixels, encode_in};
    let dir = tempfile::tempdir().unwrap();
    let icc = rgb_profile();
    let kept = |path: &Path| {
        let bytes = std::fs::read(path).unwrap();
        let dpi = repriseapp::decode::dpi(&bytes);
        (repriseapp::decode::profile(&bytes).rgb() == Some(&icc), dpi)
    };
    let path = dir.path().join("photo.jpg");
    let photo = encode_in(Pixels::Rgb(&[90; 96]), 8, 4, &Still::Jpg(90), Some(&icc)).unwrap();
    let photo = repriseapp::decode::with_dpi(photo.bytes, Some(300));
    std::fs::write(&path, photo).unwrap();
    let all = (true, Some(300));
    let mut p = Paint::new(Some(path.clone()));
    p.doc.img.set(1, 1, crate::bitmap::BLACK);
    p.doc.dirty = true;
    p.save();
    assert_eq!(kept(&path), all, "Save");
    p.saveas_dialog();
    p.saveas_driven(Driven::Picked(dir.path().join("copy.png")));
    assert_eq!(kept(&dir.path().join("copy.png")), all, "Save As");

    p.rescue_dir = Some(dir.path().join("recovery"));
    p.doc.dirty = true;
    p.emergency();
    let left = recovery_files(&dir.path().join("recovery")).remove(0);
    let mut next = Paint::new(None);
    next.recovered_answered(left, Some(0));
    next.saveas_dialog();
    next.saveas_driven(Driven::Picked(dir.path().join("again.png")));
    assert_eq!(kept(&dir.path().join("again.png")), all, "recovered");

    next.confirm(Then::New);
    next.saveas_dialog();
    next.saveas_driven(Driven::Picked(dir.path().join("new.png")));
    assert_eq!(kept(&dir.path().join("new.png")), (false, None), "a new picture");
}

/// 2x2 of 16 bits a channel.
fn deep_png() -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[9; 24], 2, 2, image::ExtendedColorType::Rgb16)
        .unwrap();
    bytes
}

/// Black, with an `acTL` of two frames; only the first is stored.
fn animated_png() -> Vec<u8> {
    // Length 8, "acTL", 2 frames, endless, and the CRC.
    const ACTL: [u8; 20] =
        [0, 0, 0, 8, b'a', b'c', b'T', b'L', 0, 0, 0, 2, 0, 0, 0, 0, 0xf3, 0x8d, 0x93, 0x70];
    let mut bytes = black_png();
    // After the signature and IHDR.
    bytes.splice(33..33, ACTL);
    bytes
}

#[test]
fn the_first_save_over_an_animated_or_a_16_bit_png_asks_and_no_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pic.png");
    for (bytes, lost) in [
        (animated_png(), Some("Only the frame shown is kept.")),
        (deep_png(), Some("Its colors are kept at 8 bits.")),
        (black_png(), None),
    ] {
        std::fs::write(&path, &bytes).unwrap();
        let mut p = Paint::new(Some(path.clone()));
        p.doc.dirty = true;
        p.save();
        let asked = prompt_text(&p);
        let Some(lost) = lost else {
            assert_eq!((asked, p.doc.dirty), (None, false));
            continue;
        };
        let asked = asked.expect(lost);
        assert!(asked.contains(&format!("about the picture. {lost}\n")), "{asked}");
        answer(&mut p, Some(1));
        assert!(p.doc.dirty && std::fs::read(&path).unwrap() == bytes, "No");
        p.save();
        answer(&mut p, Some(0));
        assert!(!p.doc.dirty && std::fs::read(&path).unwrap() != bytes, "Yes");
    }
}

#[test]
fn a_recovered_picture_is_not_saved_onto_its_own_recovery_file() {
    let dir = tempfile::tempdir().unwrap();
    let kept = dir.file("kept.png", black_png());
    let mut p = Paint::new(None);
    p.recovered_answered(kept.clone(), Some(0));
    p.saveas_dialog();
    for gone in [false, true] {
        if gone {
            std::fs::remove_file(&kept).unwrap();
        }
        p.saveas_driven(Driven::Picked(kept.clone()));
        let text = prompt_text(&p).expect("a box");
        assert!(text.contains("holds this unsaved picture"), "{text}");
        assert!(p.saveas.is_some() && p.doc.dirty && kept.exists() != gone);
        p.prompt.close();
    }
}

#[test]
fn a_close_with_the_button_down_asks_to_save_the_stroke() {
    let (mut p, mut ctx) = fresh();
    pick(&mut p, &mut ctx, Tool::Pencil);
    let l = p.lay(&ctx);
    let (from, to) = (at(&p, &l, 1, 1), at(&p, &l, 6, 1));
    p.event(MAIN, press(from.0, from.1, BTN_LEFT), &mut ctx);
    p.event(MAIN, motion(to.0, to.1), &mut ctx);
    assert!(!p.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    let (what, _) = prompt_up(&p).expect("Save changes is up");
    assert_eq!(what, Prompt::SaveChanges(Then::Quit));
}

#[test]
fn the_colours_and_the_line_width_stay_through_open_new_a_scan_and_a_recovered_picture() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.file("next.png", black_png());
    let mut p = Paint::new(None);
    (p.doc.primary, p.doc.secondary, p.doc.opts.width) = (RED, BLACK, 5);
    let open = |p: &mut Paint| p.open_driven(Driven::Picked(path.clone()), &test_ctx());
    type Show<'a> = &'a dyn Fn(&mut Paint) -> Reply;
    let shows: [(&str, Show); 4] = [
        ("open", &open),
        ("new", &|p| p.confirm(Then::New)),
        ("scan", &|p| {
            p.scanned(Bitmap::new(2, 2, WHITE));
            Reply::none()
        }),
        ("recovered", &|p| p.recovered_answered(path.clone(), Some(0))),
    ];
    for (how, show) in shows {
        p.scroll.across.top = 9;
        show(&mut p);
        let kept = (p.doc.primary, p.doc.secondary, p.doc.opts.width);
        assert_eq!(kept, (RED, BLACK, 5), "{how}");
        assert_eq!(p.scroll.across.top, 0, "{how}");
    }
}

#[test]
fn a_picture_larger_than_the_view_comes_at_fit_to_window_and_a_smaller_one_at_100_percent() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = test_ctx();
    let draw = |p: &mut Paint| {
        let (w, h) = ctx.size;
        p.draw(MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
    };
    type Show = fn(&mut Paint, &Path);
    let shows: [(&str, Show); 5] = [
        ("New", |p, _| {
            p.confirm(Then::New);
        }),
        ("command line", |p, path| *p = Paint::new(Some(path.into()))),
        ("Open", |p, path| {
            let dialog = test_ctx().with_size((90, 90));
            p.open_driven(Driven::Picked(path.into()), &dialog);
        }),
        ("scan", |p, path| p.scanned(file::load(path).unwrap())),
        ("recovered", |p, path| {
            p.recovered_answered(path.into(), Some(0));
        }),
    ];
    for (size, zoom) in [((1500, 300), Zoom::over(3)), ((90, 90), view::ACTUAL)] {
        let path = dir.path().join(format!("{}.png", size.0));
        file::save(&Bitmap::new(size.0, size.1, BLACK), &path, &PNG).unwrap();
        for (how, show) in shows {
            let mut p = Paint::new(None);
            p.zoom_to(Zoom::times(8), None, &ctx);
            show(&mut p, &path);
            draw(&mut p);
            let want = match how {
                "New" => (NEW_SIZE.0, view::ACTUAL),
                _ => (size.0, zoom),
            };
            assert_eq!((p.doc.img.w, p.zoom), want, "{how}");
            p.zoom_to(Zoom::times(2), None, &ctx);
            draw(&mut p);
            assert_eq!(p.zoom, Zoom::times(2), "{how}: a zoom picked later stays");
        }
    }
}

/// Room for a picture of `w` by `h` and no larger.
fn cap_for(w: u64, h: u64) -> u64 {
    w * h * 16
}

#[test]
fn attributes_and_a_resize_past_memory_are_refused_and_change_nothing() {
    let mut ctx = test_ctx();
    for (kind, fields) in [
        (dialogs::Kind::Attributes, ["width", "height"]),
        (dialogs::Kind::Stretch, ["resize-h", "resize-v"]),
    ] {
        let mut p = Paint::new(None);
        p.doc.img = Bitmap::new(100, 100, WHITE);
        p.memory_cap = cap_for(280, 300);
        p.open_dialog(kind);
        let f = &mut p.dialog.as_mut().unwrap().1;
        f.set_combo("filter", 0);
        for field in fields {
            set_edit(f, field, "300");
        }
        p.event(DIALOG, key(0xff0d, false), &mut ctx);
        let text = "A picture of this size is too large for this computer's memory.";
        assert_eq!(prompt_text(&p).as_deref(), Some(text), "{kind:?}");
        assert!(p.dialog.is_some() && !p.doc.dirty && !p.fx.applying);
        assert_eq!((p.doc.img.w, p.doc.img.h), (100, 100));
    }
}

#[test]
fn a_paste_grows_the_picture_only_as_far_as_memory_holds() {
    let (mut p, mut ctx) = fresh();
    p.memory_cap = 0;
    p.event(MAIN, Event::PastedImage(black_png()), &mut ctx);
    assert!(p.doc.sel.is_some(), "one that fits the sheet takes no more");

    let mut p = Paint::new(None);
    p.memory_cap = cap_for(480, 330);
    assert!(!p.paste_picture(Bitmap::new(10, 331, BLACK), &ctx));
    assert_eq!(prompt_text(&p).as_deref(), Some("This picture is too large to open."));
    assert!(p.doc.sel.is_none() && p.doc.img.h == 320);
    p.prompt.close();
    assert!(p.paste_picture(Bitmap::new(10, 330, BLACK), &ctx));
    assert_eq!(p.doc.img.h, 330);
}

#[test]
fn a_sizing_drag_stops_at_the_area_memory_holds() {
    let cap = cap_for(200, 100);
    for (size, held) in [
        ((200, 100), (200, 100)),
        ((400, 50), (400, 50)),
        ((100, 900), (100, 200)),
        ((900, 100), (200, 100)),
        ((400, 400), (200, 100)),
        ((5, 9000), (5, 4000)),
    ] {
        assert_eq!(effects::held_size(size, (100, 100), cap), held, "{size:?}");
    }
    let past = effects::held_size((400, 300), (300, 300), cap);
    assert_eq!(past, (300, 300), "a picture past it keeps its size");

    let (mut p, mut ctx) = fresh();
    p.doc.img = Bitmap::new(40, 30, WHITE);
    let (x, y) = handle_point(&p, &ctx, sizehandles::Handle::Right);
    let edge = p.lay(&ctx).view.right();
    // By the pointer, then by the view that scrolls under it.
    for (to, most) in [(x + 100, 60), (edge + 10, ctx.size.0 + 100)] {
        p.memory_cap = cap_for(most as u64, 30);
        p.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
        let mut reply = p.event(MAIN, motion(to, y), &mut ctx);
        while reply.tick {
            reply = p.event(MAIN, Event::Tick, &mut ctx);
        }
        assert_eq!(p.sizing.unwrap().size, (most, 30));
        p.event(MAIN, key(0xff1b, false), &mut ctx);
        p.event(MAIN, release(to, y, BTN_LEFT), &mut ctx);
    }
}
