use super::*;
use crate::interface::Interface;
use std::time::Duration;

const SIZE: (u32, u32) = (240, 260);

fn sheet() -> Form {
    let note = ["Notes keep their lines.", "Even past", "their rect."];
    let mut form = Form::new(vec![
        Item::group("box", Rect::new(8, 10, 224, 100), "Printer"),
        Item::label_at(
            "long",
            16,
            30,
            90,
            "HP LaserJet 4250 PostScript Printer Driver, second floor",
        ),
        Item::check("check", 16, 54, "&Keep printed\ndocuments").checked(true),
        Item::radio("radio", 16, 82, "Print &directly", "how"),
        Item::edit("edit", Rect::new(16, 120, 120, 21), "text", true),
        Item::lines("note", Rect::new(16, 150, 200, 13), &note),
        Item::lines(
            "wrapped",
            Rect::new(150, 120, 80, 13),
            &["One long line that takes four rows of a narrow note"],
        ),
        Item::button("apply", Rect::new(60, 226, 75, 23), "Apply", true, false),
        Item::button("ok", Rect::new(150, 226, 75, 23), "OK", true, true),
    ]);
    form.focus = None;
    form
}

fn paint(c: &mut Canvas, text: &TextRenderer, theme: &Theme, form: &Form, clip: Option<Rect>) {
    c.set_clock(Some(Duration::from_millis(400)));
    let all = c.bounds();
    c.with_clip(clip.unwrap_or(all), |c| {
        c.clear_rect(all);
        c.fill_rect(all, theme.colors.button_face);
        draw(c, text, &theme.paint(), form, true, PX);
    });
}

#[test]
fn a_clipped_draw_is_that_part_of_a_whole_one_and_keeps_what_was_noted() {
    let text = tr();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(look);
        for scale in [1, 2] {
            let form = sheet();
            let mut whole = Canvas::with_scale(SIZE.0, SIZE.1, scale);
            paint(&mut whole, &text, &theme, &form, None);
            let noted = || {
                let r = &form.rendered;
                let mut choices = r.choice_labels.borrow().clone();
                choices.sort_by_key(|(i, _)| *i);
                (r.ellipsized.borrow().clone(), choices)
            };
            let (before, asked) = (noted(), whole.take_frame_ask());
            assert_eq!(before.0, [(1, None)]);
            for y in (0..SIZE.1 as i32).step_by(7) {
                let band = Rect::new(0, y, SIZE.0 as i32, 7);
                let mut c = whole.clone();
                paint(&mut c, &text, &theme, &form, Some(band));
                assert!(c.pixels == whole.pixels, "{look:?}@{scale}, rows from {y}");
                assert_eq!(noted(), before, "{look:?}@{scale}, rows from {y}");
                assert_eq!(
                    c.take_frame_ask().is_some(),
                    asked.is_some(),
                    "the default button's pulse goes on"
                );
            }
        }
    }
}

#[test]
fn only_items_the_clip_leaves_out_are_skipped() {
    let text = tr();
    let theme = Theme::default();
    let mut form = sheet();
    let mut c = Canvas::new(SIZE.0, SIZE.1);
    paint(&mut c, &text, &theme, &form, None);
    let drawn = |form: &Form, c: &mut Canvas, clip: Rect| -> Vec<&'static str> {
        c.with_clip(clip, |c| {
            (0..form.items.len())
                .filter(|&i| !left_out(c, &text, form, i, 1, PX))
                .map(|i| form.items[i].id)
                .collect()
        })
    };
    let foot = Rect::new(150, 226, 75, 23);
    assert_eq!(drawn(&form, &mut c, foot), ["apply", "ok"]);
    assert_eq!(
        drawn(&form, &mut c, Rect::new(0, 180, 240, 2)),
        ["note", "wrapped", "ok"],
        "both notes hold more lines than their rects; the default button always draws"
    );
    form.focus = form.items.iter().position(|it| it.id == "edit");
    assert_eq!(drawn(&form, &mut c, foot), ["edit", "apply", "ok"]);
}
