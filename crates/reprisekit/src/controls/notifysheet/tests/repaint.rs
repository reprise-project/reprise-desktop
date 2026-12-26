use super::*;

fn reply_sheet(theme: &Theme, when: &str, body: &str, reply: bool) -> SheetLayout {
    let c = SheetContent {
        when,
        actions: &["Open", "Mark read"],
        reply: reply.then_some(REPLY),
        ..content("Chat", "Ana", body)
    };
    sheet_layout(theme, &text(), SheetShape::Lozenge, &c, reply).unwrap()
}

#[test]
fn a_sheet_on_kept_glass_matches_one_drawn_whole() {
    let (theme, t) = (glass(false, 2), text());
    let lay = reply_sheet(&theme, "now", "Hi", false);
    let mut kept = SheetGlass::default();
    for hot in [None, Some(NotifyHit::Button(0)), Some(NotifyHit::Body), None] {
        let icons = SheetIcons::default();
        let whole = at_rest(&theme, &t, &lay, icons, hot);
        let drawn = kept.draw(&theme, &t, &lay, icons, None, None, hot, None);
        assert_eq!(fnv(&drawn), fnv(&whole), "{hot:?}");
    }
    assert_eq!(kept.builds(), 2, "one glass per rim");
}

#[test]
fn a_caret_blink_or_an_age_tick_paints_no_glass_and_a_resize_paints_one() {
    let (theme, t) = (glass(false, 2), text());
    let edit = TextEdit::new("On my way", false);
    let field = ReplyField { edit, ..Default::default() };
    let mut kept = SheetGlass::default();
    let mut draw = |lay: &SheetLayout, shown: bool| {
        let reply = Some((&field, Caret::new(true, shown), None));
        kept.draw(&theme, &t, lay, SheetIcons::default(), None, None, None, reply);
        kept.builds()
    };
    let now = reply_sheet(&theme, "now", "Hi", true);
    assert_eq!(draw(&now, true), 1);
    assert_eq!(draw(&now, false), 1, "a caret blink");
    let later = reply_sheet(&theme, "1 min ago", "Hi", true);
    assert_eq!(draw(&later, false), 1, "an age tick");
    let long = "A body long enough to wrap onto a second line and grow the sheet taller";
    let taller = reply_sheet(&theme, "1 min ago", long, true);
    assert!(taller.sheet.height > later.sheet.height);
    assert_eq!(draw(&taller, false), 2, "a taller sheet");
}
