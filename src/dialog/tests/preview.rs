use super::*;

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_key_aid_preview() {
    use crate::keyfilter::Aid;
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let boxes: Vec<((i32, i32), Canvas)> = [Aid::StickyKeys, Aid::SlowKeys, Aid::MouseKeys]
        .into_iter()
        .map(|aid| {
            let mut d = Dialog::key_aid_prompt(aid, true);
            d.fit(&theme, &text, 1);
            let l = DialogLayout::compute(&theme, &d);
            let c = draw_at(&theme, &text, &l, None, None, &d, None, Cues::ALL, true, None, None);
            (l.size, c)
        })
        .collect();
    let width = boxes.iter().map(|(size, _)| size.0).max().expect("three boxes");
    let height: i32 = boxes.iter().map(|(size, _)| size.1 + 8).sum();
    let mut out = Canvas::new(width as u32, height as u32);
    out.fill_rect(out.bounds(), theme.colors.background);
    let mut y = 0;
    for (size, c) in &boxes {
        out.blit_canvas(0, y, c);
        y += size.1 + 8;
    }
    reprisekit::raster::write_preview(&out, "key-aid-preview.png");
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_dialogs_preview() {
    for (theme, name) in
        [(Theme::default(), "dialogs-preview.png"), (blue(), "dialogs-blue-preview.png")]
    {
        dialogs_preview(&theme, name);
    }
}

fn dialogs_preview(theme: &Theme, file: &str) {
    use crate::icontheme::{IconCache, IconTheme};
    let theme = theme.clone();
    let text = TextRenderer::load(&FontConfig::default());
    let mut icons = IconCache::new(IconTheme::load(
        reprisebus::testsession::icons(),
        &IconTheme::default_roots(),
    ));
    let dialogs = [
        (Dialog::run(&history()), false),
        (Dialog::run(&history()), true),
        (Dialog::confirm_hide(crate::desktop::Place::Computer, "Computer"), false),
        (Dialog::end_program("signal-desktop", crate::hang::Proc::bare(1234)), false),
        (log_off(), false),
        (turn_off(), false),
    ];
    let canvases: Vec<Canvas> = dialogs
        .into_iter()
        .map(|(mut d, open)| {
            d.fit(&theme, &text, 1);
            if open {
                d.key(Key::Drop);
            }
            let d = &d;
            let l = DialogLayout::compute(&theme, d);
            let icon = d.icon.as_deref().and_then(|n| icons.get(n, ICON_PX));
            let caption = d.icon.as_deref().and_then(|n| icons.get(n, theme.icon_size()));
            let c = draw_at(
                &theme,
                &text,
                &l,
                icon.as_ref(),
                caption.as_ref(),
                d,
                None,
                Cues::ALL,
                true,
                None,
                None,
            );
            match draw_drop(&theme, &text, d) {
                Some((list, at)) => with_drop(&c, &list, at),
                None => c,
            }
        })
        .collect();
    let gap = 8;
    let w = canvases.iter().map(|c| c.width).max().unwrap() as i32 + 2 * gap;
    let h: i32 = canvases.iter().map(|c| c.height as i32 + gap).sum::<i32>() + gap;
    let mut out = Canvas::new(w as u32, h as u32);
    out.fill_rect(out.bounds(), theme.colors.background);
    let mut y = gap;
    for c in &canvases {
        out.blit_canvas(gap, y, c);
        y += c.height as i32 + gap;
    }
    reprisekit::raster::write_preview(&out, file);
}

fn with_drop(dialog: &Canvas, list: &Canvas, at: Rect) -> Canvas {
    let all = Rect::new(0, 0, dialog.width as i32, dialog.height as i32).union(&at);
    let mut c = Canvas::new(all.width as u32, all.height as u32);
    c.blit_canvas(-all.x, -all.y, dialog);
    c.blit_over(at.x - all.x, at.y - all.y, list);
    c
}
