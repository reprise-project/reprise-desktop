use super::cued;
use super::glass_controls::{
    render_glass_choices, render_glass_fields, render_glass_menus, render_glass_scrollbars,
};
use super::sheets::render_glass_sheet;
use crate::interfaces;
use reprisekit::classic::frame::{CaptionButton, Chrome, FrameGeometry, FrameState, Glow};
use reprisekit::glass::contrast::Contrast;
use reprisekit::glass::{Settings, Style};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::Canvas;
use reprisekit::taskbar::{Attention, TaskEntry, TaskbarCounts, TaskbarLayout, TaskbarState};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{FontConfig, Theme};

const W: i32 = 640;
const LIT_W: i32 = 820;

/// Glass, then Onyx, in each High Contrast scheme at scale `n`: a focused and an unfocused frame,
/// the close box lit, and the taskbar with a lit, an open and a flashing button.
pub fn render_glass_contrast(n: i32) -> Canvas {
    let rows: Vec<Canvas> = [Style::Glass, Style::Onyx]
        .into_iter()
        .flat_map(|style| Contrast::ALL.map(|c| contrast_row(style, c, n)))
        .collect();
    stack(&rows, n)
}

/// [`render_glass_contrast`]'s Glass rows of controls, menus and fields in each scheme.
pub fn render_glass_contrast_controls() -> Canvas {
    let rows: Vec<Canvas> = Contrast::ALL
        .into_iter()
        .flat_map(|c| {
            let theme = theme(Style::Glass, c);
            [
                render_glass_sheet(&theme),
                render_glass_choices(&theme),
                render_glass_fields(&theme),
                render_glass_scrollbars(&theme),
                render_glass_menus(&theme),
                held_parts(&theme),
                held_parts(&self::theme(Style::Onyx, c)),
            ]
        })
        .collect();
    stack(&rows, 1)
}

/// Each part that fills when held, hovered over held, then a hovered tab beside the open one.
fn held_parts(theme: &Theme) -> Canvas {
    use reprisekit::raster::Rect;
    use reprisekit::style::{Part, State};
    let st = theme.look.style().expect("Glass is styled");
    let mut row = Canvas::new(W as u32, 60);
    row.fill_rect(row.bounds(), theme.colors.button_face);
    let parts = [
        (Part::PushButton, 50),
        (Part::ComboList, 50),
        (Part::ComboDrop, 17),
        (Part::CalcDigit, 34),
        (Part::CalcOperator, 34),
        (Part::CalcMemory, 34),
        (Part::ToolbarButton, 40),
        (Part::ToolbarDrop, 14),
        (Part::CommandButton, 50),
        (Part::HeaderItem, 50),
    ];
    let mut x = 6;
    for (part, w) in parts {
        for (y, state) in [(6, State::Hot), (32, State::Pressed)] {
            st.draw(&mut row, Rect::new(x, y, w, 22), part, state, 1);
        }
        x += w + 6;
    }
    for (y, state) in [(6, State::Hot), (32, State::Checked)] {
        st.draw(&mut row, Rect::new(x, y, 50, 22), Part::TabItem, state, 1);
    }
    row
}

/// Glass, then Onyx, in each High Contrast scheme at scale `n`: a push button at rest, hovered,
/// as the default, focused and held, then a scroll arrow, a spin arrow, a calculator key, a tab, a
/// command box and a header item each at rest and hovered.
pub fn render_glass_contrast_lit(n: i32) -> Canvas {
    let rows: Vec<Canvas> = [Style::Glass, Style::Onyx]
        .into_iter()
        .flat_map(|style| Contrast::ALL.map(|c| lit_parts(&theme(style, c).scaled(n), n)))
        .collect();
    stack(&rows, n)
}

fn lit_parts(theme: &Theme, n: i32) -> Canvas {
    use reprisekit::look::widgets::draw_button;
    use reprisekit::pointer::Interaction;
    use reprisekit::raster::Rect;
    use reprisekit::style::{Part, State};
    let text = TextRenderer::load(&FontConfig::default());
    let st = theme.look.style().expect("Glass is styled");
    let p = theme.paint();
    let mut row = Canvas::new((LIT_W * n) as u32, (36 * n) as u32);
    row.fill_rect(row.bounds(), theme.colors.button_face);
    let at = |x: i32, w: i32| Rect::new(x * n, 6 * n, w * n, 23 * n);
    let (idle, hot, held) = (Interaction::Idle, Interaction::Hot, Interaction::Pressed);
    let buttons = [
        (false, idle, false),
        (false, hot, false),
        (true, idle, false),
        (false, idle, true),
        (false, held, false),
    ];
    let mut x = 6;
    for (default, ptr, focus) in buttons {
        let px = theme.fonts.size_px;
        draw_button(
            &mut row,
            &text,
            &p,
            at(x, 60),
            "",
            default,
            ptr,
            true,
            focus,
            px,
        );
        x += 66;
    }
    let parts = [
        (Part::ScrollArrowUp, 17, 17),
        (Part::SpinUp, 15, 9),
        (Part::CalcDigit, 34, 23),
        (Part::TabItem, 40, 20),
        (Part::CommandButton, 40, 23),
        (Part::HeaderItem, 40, 23),
    ];
    for (part, w, h) in parts {
        for state in [State::Normal, State::Hot] {
            let r = Rect::new(x * n, 6 * n, w * n, h * n);
            st.draw(&mut row, r, part, state, n);
            x += w + 4;
        }
        x += 6;
    }
    let mut out = Canvas::with_scale(LIT_W as u32, 36, n);
    out.in_device_px(|d| d.blit_canvas(0, 0, &row));
    out
}

fn theme(style: Style, c: Contrast) -> Theme {
    let g = Settings {
        style,
        contrast: Some(c),
        ..Settings::default()
    };
    cued(interfaces::theme_with(
        Interface::Glass,
        reprisekit::blue::Variant::default(),
        false,
        &g,
    ))
}

fn contrast_row(style: Style, c: Contrast, n: i32) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = theme(style, c).scaled(n);
    let st = theme.look.style().expect("Glass is styled");
    let caption_text = TextRenderer::load(&st.caption_text.font());
    let start_text = TextRenderer::load(&st.start_text.font());
    let mut row = Canvas::with_scale(W as u32, 200, n);
    row.fill_rect(row.bounds(), theme.colors.background);
    let frame = |active: bool, lit: Option<CaptionButton>| {
        let g = FrameGeometry::layout(&theme.metrics, 280, 90, false, Chrome::WINDOW);
        let mut f = Canvas::with_scale(g.total.0 as u32, g.total.1 as u32, n);
        let state = FrameState {
            title: c.name(),
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(lit),
            icon: None,
            tabbed: false,
        };
        look::draw_frame(&mut f, &theme, &text, &caption_text, &g, &state);
        f.fill_rect(g.client, theme.colors.window);
        f
    };
    row.blit_over(10, 10, &frame(true, None));
    row.blit_over(330, 10, &frame(false, Some(CaptionButton::Close)));
    let task = |title: &str, active: bool, attention| TaskEntry {
        title: title.into(),
        active,
        attention,
        icon: None,
        glow: None,
        keep: 0,
    };
    let state = TaskbarState {
        tasks: vec![
            task("Notepad", false, Attention::None),
            task("Explorer", true, Attention::None),
            task("Paint", false, Attention::Steady),
        ],
        task_hot: Some(0),
        clock: "3:45 PM".into(),
        ..TaskbarState::default()
    };
    let counts = TaskbarCounts {
        tasks: state.tasks.len(),
        tray: 1,
        ..TaskbarCounts::default()
    };
    let unscaled = theme.scaled(1);
    let layout = TaskbarLayout::compute(
        &unscaled.metrics,
        &unscaled.taskbar_shape(),
        W,
        true,
        counts,
        text.measure("3:45 PM", false, unscaled.fonts.size_px),
    );
    let mut bar = Canvas::new((W * n) as u32, (layout.height * n) as u32);
    look::draw_taskbar(
        &mut bar,
        &theme,
        &text,
        &start_text,
        &layout.scaled(n),
        &state,
    );
    let y = (200 - layout.height) * n;
    row.in_device_px(|d| d.blit_canvas(0, y, &bar));
    row
}

fn stack(rows: &[Canvas], n: i32) -> Canvas {
    let gap = 10;
    let w = rows.iter().map(|r| r.width).max().unwrap_or(0);
    let h: i32 = rows.iter().map(|r| r.height as i32 + gap).sum();
    let mut c = Canvas::with_scale(w, h as u32, n);
    let mut y = 0;
    for r in rows {
        c.blit_over(0, y, r);
        y += r.height as i32 + gap;
    }
    c
}
