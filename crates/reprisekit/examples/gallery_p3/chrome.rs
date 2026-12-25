use crate::taskbar::{paint_bar, task};
use reprisekit::classic::frame::{Chrome, FrameGeometry, FrameState, Glow};
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::taskbar::{TaskbarCounts, TaskbarLayout, TaskbarState};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;

pub const HEIGHT: i32 = 150;

pub fn draw(c: &mut Canvas, theme: &Theme, text: &TextRenderer, r: Rect) {
    let style = theme.look.style().expect("a Blue theme is styled");
    let caption_text = TextRenderer::load(&style.caption_text.font());
    c.fill_rect(r, theme.colors.background);
    for (i, active) in [true, false].into_iter().enumerate() {
        let (x, y) = (r.x + 10 + i as i32 * 310, r.y + 8);
        let g = FrameGeometry::layout(&theme.metrics, 290, 60, false, Chrome::WINDOW)
            .translated(-x, -y);
        look::draw_frame(
            c,
            theme,
            text,
            &caption_text,
            &g,
            &FrameState {
                title: "Notes",
                active,
                maximized: false,
                pressed: None,
                glow: Glow::lit(None),
                icon: None,
                tabbed: false,
            },
        );
        c.fill_rect(g.client, theme.colors.window);
    }
    let clock = "4:02 PM";
    let layout = TaskbarLayout::compute(
        &theme.metrics,
        &style.taskbar,
        r.width,
        true,
        TaskbarCounts { tasks: 3, tray: 1, ..TaskbarCounts::default() },
        text.measure(clock, false, theme.fonts.size_px),
    );
    let state = TaskbarState {
        orb_glow: 100,
        task_hot: Some(2),
        tasks: vec![task("Notes", false), task("p3", true), task("Calculator", false)],
        tray_icons: vec![Some(
            reprisekit::interfaces::tray_art(
                reprisekit::interfaces::interface_of(theme),
                reprisekit::trayart::TrayArt::Sharing,
                16,
            )
            .into(),
        )],
        clock: clock.into(),
        ..TaskbarState::default()
    };
    let bar = paint_bar(theme, text, &layout, &state);
    c.blit_canvas(r.x, r.y + r.height - layout.height - 4, &bar);
}
