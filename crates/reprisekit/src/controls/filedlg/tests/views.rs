use super::*;

/// The Views popup is 108 px tall (six 17 px rows and the 3 px border).
#[test]
fn views_popup_is_a_context_menu_under_its_button() {
    let text = text();
    let mut d = sample();
    let r = R;
    assert!(matches!(
        d.click(r, Some(Hit::ToolBar(TOOLBAR_VIEWS)), Mods::default()),
        Event::Redraw
    ));
    assert!(d.views_open);
    let lay = d.layout(&text, 11, r, &ControlMetrics::CLASSIC);
    let (p, menu) = lay
        .views
        .as_ref()
        .expect("the popup is laid out while open");
    let p = *p;
    assert_eq!(p.height, 6 * 17 + 6);
    assert_eq!(p.y, lay.toolbar_rects[TOOLBAR_VIEWS].bottom());
    assert_eq!(p.x, lay.toolbar_rects[TOOLBAR_VIEWS].x);
    let third = menu.rows[2];
    let (x, y) = (
        p.x + third.x + third.width / 2,
        p.y + third.y + third.height / 2,
    );
    assert_eq!(d.hit(&text, 11, r, x, y), Some(Hit::ViewsItem(2)));
    assert_eq!(
        d.hit(&text, 11, r, p.x + 1, p.y + 1),
        None,
        "the border is not a row"
    );
    assert_eq!(d.hit(&text, 11, r, p.right() + 5, y), None);
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    d.draw(
        &mut c,
        &text,
        &classic_paint(&ColorScheme::default(), 1),
        r,
        11,
    );
    assert!(matches!(
        d.click(r, Some(Hit::ViewsItem(5)), Mods::default()),
        Event::Redraw
    ));
    assert_eq!(d.shell.mode, Mode::Details);
    assert!(!d.views_open);
}

/// The Views menu lays out as the look's own context menu at the dialog's text size: its check
/// column and gutter grow with the text, and each label fits left of the row's padding; under
/// the chrome the command bar's Views and Organize menus fit theirs.
#[test]
fn the_views_menu_takes_the_looks_gutter_and_fits_its_labels_at_every_text_size() {
    use crate::controls::menu::{ContextBitmaps, MenuStyle};
    let mut wrong = Vec::new();
    crate::interfaces::overflows(|i, theme, text| {
        let mut d = sample();
        d.set_text(theme.text);
        d.drawn_with(&theme.paint());
        // Under the chrome Views and Organize are the command bar's menus.
        if d.has_chrome() {
            use crate::controls::filedlg::chrome::Menu;
            let px = theme.fonts.size_px;
            for m in [Menu::Views, Menu::Organize] {
                d.open_menu(m, Rect::default(), false);
                for level in d.context_levels(text, px, R, theme.text) {
                    let l = &level.layout;
                    for (row, item) in l.rows.iter().zip(&level.items) {
                        let crate::controls::menu::MenuItem::Entry { label, .. } = item else {
                            continue;
                        };
                        let end = row.x + l.text_x + text.measure(label, false, px) + l.right_pad;
                        if end > row.right() {
                            wrong.push(format!(
                                "{} {px} px {m:?}: {label} ends at {end}, row at {}",
                                i.as_str(),
                                row.right()
                            ));
                        }
                    }
                }
            }
            return Vec::new();
        }
        d.views_open = true;
        let cm = theme.controls();
        let px = theme.fonts.size_px;
        let lay = d.layout(text, px, R, &cm);
        let (_, menu) = lay.views.as_ref().expect("the menu is laid out while open");
        let own = MenuStyle::context(theme, ContextBitmaps::None);
        if (menu.text_x, menu.gutter) != (own.text_x, own.gutter) {
            wrong.push(format!(
                "{} {px} px: text at {} gutter {}, the look's text at {} gutter {}",
                i.as_str(),
                menu.text_x,
                menu.gutter,
                own.text_x,
                own.gutter
            ));
        }
        for (row, (label, _)) in menu.rows.iter().zip(views_items()) {
            let end = row.x + menu.text_x + text.measure(&label, false, px) + menu.right_pad;
            if end > row.right() {
                wrong.push(format!(
                    "{} {px} px: {label} ends at {end}, row at {}",
                    i.as_str(),
                    row.right()
                ));
            }
        }
        Vec::new()
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Glass's Views menu, off the command bar's Views arrow: each view's glyph in its gutter, the
/// picked one's dot, at 100% and 200% text and at 1x and 2x.
#[test]
fn the_glass_views_menu_is_drawn_as_pinned() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for (pct, s) in [(100, 1), (100, 2), (200, 1), (200, 2)] {
        let theme = crate::interfaces::theme_for(Interface::Glass).with_form_text(pct);
        let text = TextRenderer::load(&theme.fonts);
        let mut d = sample();
        d.set_text(theme.text);
        d.follow_look(&theme.paint());
        let (w, h) = d.client();
        let r = Rect::new(0, 0, w, h);
        d.shell.mode = Mode::Tiles;
        let mut c = Canvas::with_scale(w as u32, h as u32, s);
        d.draw(&mut c, &text, &theme.paint(), r, theme.fonts.size_px);
        let views = d.drawn.5.borrow().as_ref().and_then(|l| l.bar.views);
        let (_, drop) = views.expect("the command bar shows Views");
        let at = (drop.x + 2, drop.y + 2);
        let hit = d.hit(&text, theme.fonts.size_px, r, at.0, at.1);
        assert_eq!(
            hit,
            Some(Hit::Commands(crate::controls::commandbar::Hit::ViewsDrop))
        );
        d.press_with(&text, theme.fonts.size_px, r, hit, press_at(at), false);
        assert_eq!(
            d.context.as_ref().and_then(|c| c.menu),
            Some(chrome::Menu::Views)
        );
        d.draw(&mut c, &text, &theme.paint(), r, theme.fonts.size_px);
        got.push((format!("{pct}% @{s}"), crate::pins::fnv(&c)));
    }
    crate::pins::check("filedlg_views_menu", &got);
}

#[test]
fn a_hosted_list_or_views_menu_draws_alone_as_in_the_dialog_and_is_hit_where_it_was_put() {
    let text = Rc::new(text());
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let shot = |d: &FileDlg| {
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        d.draw(&mut c, &text, &paint, R, 11);
        c
    };
    let opens = [
        Hit::LookIn(combo::Hit::Drop),
        Hit::FileType(combo::Hit::Drop),
        Hit::ToolBar(TOOLBAR_VIEWS),
    ];
    for open in opens {
        let mut d = sample();
        d.fields.filters = vec!["Text (*.txt)".into(), "All Files (*.*)".into()];
        d.filetype = Combo::new(&["Text (*.txt)", "All Files (*.*)"], 0, 2);
        d.set_listing(folder(1, None, vec![dir("Docs")]));
        let popped = |d: &mut FileDlg| -> Vec<Spot> {
            Popped {
                dlg: d,
                text: text.clone(),
                px: 11,
            }
            .spots()
        };
        assert!(popped(&mut d).is_empty(), "{open:?}: nothing while closed");
        d.click(R, Some(open), Mods::default());
        let whole = shot(&d);
        let a = popped(&mut d)[0].rect;
        let mut p = Popped {
            dlg: &mut d,
            text: text.clone(),
            px: 11,
        };
        let mut own = Canvas::new(a.width as u32, a.height as u32);
        p.draw_level(0, &mut own, (-a.x, -a.y), &theme, &text);
        for y in 0..a.height {
            // Past the dialog only the popup of its own shows the menu.
            for x in 0..a.width.min(R.right() - a.x) {
                assert_eq!(
                    own.get(x, y),
                    whole.get(a.x + x, a.y + y),
                    "{open:?} ({x}, {y})"
                );
            }
        }
        p.host();
        let spot = p.spots()[0];
        let b = spot.rect;
        assert_eq!((b.width, b.height), (a.width, a.height), "{open:?}");
        let home = match spot.anchor {
            Anchor::Below(under) => (under.x, under.bottom()),
            Anchor::Point(x, y) => (x, y),
            Anchor::Beside { .. } => panic!("{open:?}: a root level"),
        };
        assert_eq!((b.x, b.y), home, "{open:?}");
        match open {
            Hit::FileType(_) => assert!(b.y > a.y, "{open:?}: under the field, not over it"),
            _ => assert_eq!(b, a, "{open:?}: where the dialog showed it"),
        }
        p.place(0, (900, 700));
        let bare = shot(&d);
        assert!(
            (0..a.height).any(|y| bare.get(a.x + 4, a.y + y) != whole.get(a.x + 4, a.y + y)),
            "{open:?}: the dialog leaves it out"
        );
        let lay = d.layout(&text, 11, R, &ControlMetrics::CLASSIC);
        let (at, want) = match open {
            Hit::LookIn(_) => ((905, 702), Hit::LookIn(combo::Hit::Row(0))),
            Hit::FileType(_) => (
                (905, 702 + d.filetype.row_h(&ControlMetrics::CLASSIC)),
                Hit::FileType(combo::Hit::Row(1)),
            ),
            _ => {
                let (r, menu) = lay.views.as_ref().unwrap();
                assert_eq!((r.x, r.y), (900, 700));
                let row = menu.rows[2];
                (
                    (r.x + row.x + row.width / 2, r.y + row.y + row.height / 2),
                    Hit::ViewsItem(2),
                )
            }
        };
        assert_eq!(d.hit(&text, 11, R, at.0, at.1), Some(want), "{open:?}");
    }
}

#[test]
fn files_of_type_hangs_its_list_under_the_field_on_a_popup_and_over_it_in_the_dialog() {
    let text = Rc::new(text());
    let mut d = sample();
    d.fields.filters = vec!["Text (*.txt)".into(), "All Files (*.*)".into()];
    d.filetype = Combo::new(&["Text (*.txt)", "All Files (*.*)"], 0, 2);
    d.set_listing(folder(1, None, vec![file("a.txt")]));
    d.click(R, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    let lay = d.layout(&text, 11, R, &ControlMetrics::CLASSIC);
    let field = lay.filetype.field;
    assert_eq!(
        lay.filetype.list.bottom(),
        field.y,
        "the dialog's own list opens over the field, whose row is too near the bottom edge"
    );
    let mut p = Popped {
        dlg: &mut d,
        text: text.clone(),
        px: 11,
    };
    p.host();
    let spot = p.spots()[0];
    assert_eq!(spot.anchor, Anchor::Below(field));
    assert_eq!(
        (spot.rect.y, spot.rect.height),
        (field.bottom(), lay.filetype.list.height)
    );
}

#[test]
fn a_hosted_extra_list_draws_alone_as_in_the_dialog_and_is_hit_where_it_was_put() {
    let text = Rc::new(text());
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let mut d = with_extra();
    let (w, h) = d.min_client();
    d.set_size((w, h + 40));
    let r = Rect::new(0, 0, w, h + 40);
    let shot = |d: &FileDlg| {
        let mut c = Canvas::new(w as u32, (h + 40) as u32);
        d.draw(&mut c, &text, &paint, r, 11);
        c
    };
    let popped = |d: &mut FileDlg| -> Vec<Spot> {
        Popped {
            dlg: d,
            text: text.clone(),
            px: 11,
        }
        .spots()
    };
    shot(&d);
    assert!(popped(&mut d).is_empty(), "nothing while closed");
    let (ox, oy) = d.extra_origin(r);
    assert_eq!(oy, 40, "the rows sit 40 px lower in the taller client");
    let f = d.extra().unwrap().rect("extra-combo").unwrap();
    let field = Rect::new(f.x + ox, f.y + oy, f.width, f.height);
    let drop = d.hit(&text, 11, r, field.right() - 5, field.y + 5);
    assert!(matches!(drop, Some(Hit::Extra(_))), "{drop:?}");
    d.click(r, drop, Mods::default());
    let whole = shot(&d);
    let spot = popped(&mut d)[0];
    assert_eq!(spot.anchor, Anchor::Below(field), "under the drawn field");
    let a = spot.rect;
    assert_eq!((a.x, a.y), (field.x, field.bottom()));
    let mut p = Popped {
        dlg: &mut d,
        text: text.clone(),
        px: 11,
    };
    let mut own = Canvas::new(a.width as u32, a.height as u32);
    p.draw_level(0, &mut own, (-a.x, -a.y), &theme, &text);
    for y in 0..a.height {
        for x in 0..a.width {
            assert_eq!(own.get(x, y), whole.get(a.x + x, a.y + y), "({x}, {y})");
        }
    }
    p.host();
    p.place(0, (600, 700));
    assert_eq!(
        p.spots()[0].rect.y,
        700,
        "the list's spot is where it was put"
    );
    let bare = shot(&d);
    assert!(
        (0..a.height).any(|y| bare.get(a.x + 4, a.y + y) != whole.get(a.x + 4, a.y + y)),
        "the dialog leaves it out"
    );
    let row = 702 + Combo::new(&["a"], 0, 1).row_h(&ControlMetrics::CLASSIC);
    let pick = d.hit(&text, 11, r, 605, row);
    d.click(r, pick, Mods::default());
    let f = d.extra().unwrap();
    assert_eq!(f.combo_selected("extra-combo"), Some(1), "the second row");
    assert!(popped(&mut d).is_empty(), "the pick closes it");
}

/// The toolbar's four buttons run from its left edge and end 84 px
/// short of the client's right edge; the Views popup is laid out only
/// while it is open.
#[test]
fn toolbar_ends_84_px_short_of_the_right_edge() {
    let lay = multi(DlgMode::Open, false).layout(&text(), 11, R, &ControlMetrics::CLASSIC);
    assert_eq!(lay.toolbar_rects[0].x, lay.toolbar.x);
    assert_eq!(lay.toolbar_rects[TOOLBAR_VIEWS].right(), CLIENT.0 - 84);
    assert_eq!(lay.toolbar.right(), CLIENT.0 - 84);
    assert!(lay.views.is_none(), "no popup while it is closed");
}

/// End and a typed letter scroll the entry they reach into view once, in every mode.
#[test]
fn a_key_scrolls_the_entry_it_reaches_into_view() {
    let names = |i: usize| format!("{}{i:04}.png", if i < 1000 { "a" } else { "b" });
    for mode in [
        Mode::Thumbnails,
        Mode::Tiles,
        Mode::Icons,
        Mode::List,
        Mode::Details,
    ] {
        let mut d = sample();
        d.set_listing(folder(
            1,
            None,
            (0..2000).map(|i| file(&names(i))).collect(),
        ));
        d.shell.set_mode(mode);
        d.focus = Focus::Shell;
        let cm = ControlMetrics::CLASSIC;
        let shown = |d: &FileDlg, i: usize| {
            let lay = d.shell_layout(R, &cm);
            let cell = lay.cells[i];
            let body = lay.body;
            body.x <= cell.x
                && cell.right() <= body.right()
                && body.y <= cell.y
                && cell.bottom() <= body.bottom()
        };
        d.key(R, form::Key::End, None, Mods::default());
        assert!(shown(&d, 1999), "{mode:?}: End shows the last entry");
        d.key(R, form::Key::Home, None, Mods::default());
        d.key(R, form::Key::Char('b'), Some('b'), Mods::default());
        assert_eq!(d.shell.selection.focus, Some(1000));
        assert!(
            shown(&d, 1000),
            "{mode:?}: the typed letter's entry is shown"
        );
    }
}

/// `top` is px in Icons and rows in Details, so a Views pick starts
/// the new mode scrolled to the top-left.
#[test]
fn views_pick_resets_the_scroll() {
    let mut d = sample();
    d.shell.mode = Mode::Icons;
    d.shell.top = 400;
    d.shell.left = 30;
    d.click(R, Some(Hit::ToolBar(TOOLBAR_VIEWS)), Mods::default());
    d.click(R, Some(Hit::ViewsItem(5)), Mods::default());
    assert_eq!(d.shell.mode, Mode::Details);
    assert_eq!((d.shell.top, d.shell.left), (0, 0), "top and left are 0");
}

#[test]
fn a_reader_scrolls_a_file_in_and_focuses_the_buttons_without_pressing_them() {
    let t = text();
    let px = Theme::default().fonts.size_px;
    let mut d = sample();
    d.set_listing(folder(
        1,
        None,
        (0..200).map(|i| file(&format!("f{i}.txt"))).collect(),
    ));
    d.shell.set_mode(Mode::List);
    let cm = ControlMetrics::CLASSIC;
    let lay = d.layout(&t, px, R, &cm);
    let mid = |r: Rect| (r.x + r.width / 2, r.y + r.height / 2);
    let shell = mid(d.shell_layout(R, &cm).body);
    let picked = d.shell.selection.focus;
    assert!(matches!(d.reveal(&t, px, R, shell, 199), Event::Redraw));
    let cells = d.shell_layout(R, &cm);
    assert!(
        cells.cells[199].right() <= cells.body.right(),
        "the last file shows"
    );
    assert!(matches!(d.reveal(&t, px, R, shell, 199), Event::None));
    assert_eq!(d.shell.selection.focus, picked, "the pick stays");
    assert!(matches!(
        d.focus_at(&t, px, R, mid(lay.cancel)),
        Event::Redraw
    ));
    assert_eq!(
        d.focus,
        Focus::Cancel,
        "Cancel takes the keyboard and cancels nothing"
    );
    d.filename.set_text("a.txt");
    assert!(matches!(
        d.focus_at(&t, px, R, mid(lay.accept)),
        Event::Redraw
    ));
    assert_eq!(
        d.focus,
        Focus::Accept,
        "Open takes the keyboard and opens nothing"
    );
    assert!(matches!(
        d.focus_at(&t, px, R, mid(lay.accept)),
        Event::None
    ));
    d.lookin.open = Some(0);
    assert!(matches!(
        d.focus_at(&t, px, R, mid(lay.filetype.field)),
        Event::Redraw
    ));
    assert_eq!((d.focus, d.lookin.open), (Focus::FileType, None));
}

fn sized(name: &str, size: u64) -> shellview::Entry {
    shellview::Entry { size, ..file(name) }
}

#[test]
fn a_restored_view_opens_in_its_mode_and_sort() {
    let mut d = multi(DlgMode::Open, false);
    d.restore(Remembered {
        mode: Mode::Details,
        sort: Field::Size,
        ascending: false,
        hidden: true,
    });
    assert!(d.show_hidden());
    d.set_listing(folder(
        2,
        None,
        vec![sized("a", 1), sized("b", 3), dir("c")],
    ));
    assert_eq!(d.view(), Mode::Details);
    assert_eq!(d.shell.sort, Some((1, false)));
    assert_eq!(names(&d), ["b", "a", "c"]);
}

#[test]
fn a_sort_column_the_dialog_does_not_show_restores_as_name_ascending() {
    let mut d = multi(DlgMode::Open, false);
    d.restore(Remembered {
        mode: Mode::Thumbnails,
        sort: Field::Deleted,
        ascending: false,
        hidden: false,
    });
    assert_eq!(d.view(), Mode::Thumbnails);
    assert_eq!(d.shell.sort, Some((0, true)));
}

#[test]
fn a_views_pick_and_a_column_click_change_what_is_remembered() {
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(2, None, vec![sized("a", 1)]));
    assert_eq!(d.remembered(), Remembered::default());
    d.views_open = true;
    let details = views_items().iter().position(|(_, m)| *m == Mode::Details);
    d.click(R, details.map(Hit::ViewsItem), Mods::default());
    let date = Some(Hit::Shell(shellview::Hit::Header(3)));
    for _ in 0..2 {
        d.click(R, date, Mods::default());
        d.release();
    }
    assert_eq!(
        d.remembered(),
        Remembered {
            mode: Mode::Details,
            sort: Field::Modified,
            ascending: false,
            hidden: false,
        }
    );
}

#[test]
fn remembered_text_round_trips_and_bad_values_keep_defaults() {
    let r = Remembered {
        mode: Mode::Tiles,
        sort: Field::Kind,
        ascending: false,
        hidden: true,
    };
    assert_eq!(Remembered::parse(&r.text()), r);
    assert_eq!(Remembered::parse(""), Remembered::default());
    assert_eq!(
        Remembered::parse("view = \"huge\"\nsort = 7\nascending = maybe\nhidden = 1\n\u{0}"),
        Remembered::default()
    );
    assert_eq!(
        Remembered::parse("view = \"icons\""),
        Remembered {
            mode: Mode::Icons,
            ..Remembered::default()
        }
    );
}

/// A folder lists by Name, ascending, folders first. A click on a
/// column title sorts by it, ascending; a second click on it reverses
/// the whole order, files first. The selection stays on its entry.
#[test]
fn a_column_title_click_sorts_and_a_second_reverses() {
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(
        2,
        None,
        vec![
            sized("b.txt", 10),
            dir("Zeta"),
            sized("a.txt", 300),
            dir("alpha"),
            sized("C.txt", 20),
        ],
    ));
    assert_eq!(d.shell.sort, Some((0, true)));
    assert_eq!(names(&d), ["alpha", "Zeta", "a.txt", "b.txt", "C.txt"]);
    d.shell.selection.set_only(Some(3));
    let size = Some(Hit::Shell(shellview::Hit::Header(1)));
    d.click(R, size, Mods::default());
    d.release();
    assert_eq!(d.shell.sort, Some((1, true)));
    assert_eq!(names(&d), ["alpha", "Zeta", "b.txt", "C.txt", "a.txt"]);
    assert_eq!(d.shell.selection.focus, Some(2), "b.txt stays selected");
    d.click(R, size, Mods::default());
    d.release();
    assert_eq!(d.shell.sort, Some((1, false)));
    assert_eq!(names(&d), ["a.txt", "C.txt", "b.txt", "Zeta", "alpha"]);
    d.set_listing(folder(3, None, vec![dir("x"), sized("y", 1)]));
    assert_eq!(names(&d), ["y", "x"], "the next folder keeps the sort");
    assert_eq!(
        d.shell.selection.focus,
        Some(0),
        "and opens on its first entry"
    );
}

/// `hit` lays the dialog out at the sizes of its last draw: after a
/// draw in a look with a 17 px scrollbar, the List view's bar starts
/// 17 px up from the view's bottom, a row that is file list at 16.
#[test]
fn hit_follows_the_scrollbar_thickness_of_the_last_draw() {
    let mut d = multi(DlgMode::Open, false);
    let many = (0..60)
        .map(|i| file(&format!("a file of the folder {i}.txt")))
        .collect();
    d.set_listing(folder(1, None, many));
    let thick = ControlMetrics {
        scroll: 17,
        ..ControlMetrics::CLASSIC
    };
    let hb = d
        .shell_layout(R, &thick)
        .hscroll
        .expect("60 files overflow");
    assert_eq!(hb.height, 17);
    let (x, y) = (hb.x + 3, hb.y);
    let back = Some(Hit::Shell(shellview::Hit::HBar(BarHit::Back)));
    assert_eq!(
        d.hit(&text(), 11, R, x, y),
        Some(Hit::Shell(shellview::Hit::Background)),
        "Classic's 16 px bar starts a row lower"
    );
    use crate::look::styled::fixture::{one_part_style, solid_frames};
    use crate::style::{Layout as Stack, Part, PartImage, State};
    let caption = PartImage::new(
        solid_frames(&[crate::theme::Color::rgb(0, 0, 0)]),
        &[State::Normal],
        Stack::Vertical,
    );
    let style = one_part_style(Part::Caption, caption).with_controls(thick);
    let look = crate::look::Look::Styled(std::sync::Arc::new(style));
    let theme = Theme::default();
    let p = Paint {
        cs: &theme.colors,
        look: &look,
        s: 1,
        back: crate::look::Backdrop::Face,
        active: true,
        access_keys: true,
        maximized: false,
        text: crate::theme::TextUnits::ONE,
    };
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    d.draw(&mut c, &text(), &p, R, 11);
    assert_eq!(d.hit(&text(), 11, R, x, y), back);
}

#[test]
fn set_toolbar_icons_fills_the_four_items_in_order() {
    let mut d = sample();
    let icon = || Some(Canvas::new(1, 1));
    d.set_toolbar_icons(icon(), None, icon(), None);
    let width_of = |item: &toolbar::Item| match item {
        toolbar::Item::Button { icon, .. } | toolbar::Item::DropButton { icon, .. } => {
            icon.as_ref().map(|c| c.width)
        }
        toolbar::Item::Separator => None,
    };
    let got: Vec<Option<u32>> = d.toolbar.items.iter().map(width_of).collect();
    assert_eq!(
        got,
        vec![Some(1), None, Some(1), Some(16)],
        "Back and New Folder the host's, Up none, Views the drawn 16 px"
    );
}

#[test]
fn a_stale_entry_hit_is_ignored() {
    let mut d = sample();
    d.set_listing(folder(1, None, vec![file("a.txt"), file("b.txt")]));
    let hit = Some(Hit::Shell(shellview::Hit::Entry(1)));
    d.set_listing(folder(2, None, vec![]));
    d.click(R, hit, Mods::default());
    assert_eq!(d.shell.selection.single(), None);
    assert_eq!(d.file_name(), "");
    d.shell.selection.set_only(Some(1));
    assert!(matches!(
        d.key(R, form::Key::Enter, None, Mods::default()),
        Event::None
    ));
}

#[test]
fn an_out_of_range_views_row_keeps_the_mode() {
    let mut d = sample();
    d.click(R, Some(Hit::ToolBar(TOOLBAR_VIEWS)), Mods::default());
    d.click(R, Some(Hit::ViewsItem(9)), Mods::default());
    assert_eq!(d.shell.mode, Mode::List);
    assert!(!d.views_open);
}

/// Left, Right, Home and End arrive as edit keys and walk the view's cells as the arrows do.
#[test]
fn edit_arrow_keys_walk_the_icon_view() {
    let mut d = multi(DlgMode::Open, false);
    let names: Vec<String> = (0..12).map(|i| format!("f{i:02}.txt")).collect();
    d.set_listing(folder(1, None, names.iter().map(|n| file(n)).collect()));
    d.shell.set_mode(Mode::Icons);
    d.focus = Focus::Shell;
    d.shell.selection.set_only(Some(0));
    let mut key = |k: EditKey| {
        d.key(R, form::Key::Edit(k), None, Mods::default());
        d.shell.selection.focus
    };
    assert_eq!(
        key(EditKey::Right {
            select: false,
            word: false
        }),
        Some(1)
    );
    assert_eq!(
        key(EditKey::Left {
            select: false,
            word: false
        }),
        Some(0)
    );
    assert_eq!(key(EditKey::End { select: false }), Some(11));
    assert_eq!(key(EditKey::Home { select: false }), Some(0));
}

#[test]
fn the_wheel_scrolls_the_view_and_an_open_list() {
    let filters: Vec<String> = (0..40).map(|i| format!("Type {i}")).collect();
    let mut d = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters,
            mode: DlgMode::Open,
            multiple: false,
        },
        vec![],
    );
    let names: Vec<String> = (0..60).map(|i| format!("f{i:02}.txt")).collect();
    d.set_listing(folder(1, None, names.iter().map(|n| file(n)).collect()));
    d.shell.set_mode(Mode::Icons);
    let view = Some(Hit::Shell(shellview::Hit::Background));
    d.shell.hot = Some(3);
    assert!(matches!(d.wheel(R, view, WHEEL_ROWS), Event::Redraw));
    assert!(d.shell.top > 0, "the view scrolled down");
    assert_eq!(d.shell.hot, None, "the file under the pointer moved away");
    assert!(matches!(d.wheel(R, view, -WHEEL_ROWS), Event::Redraw));
    assert_eq!(d.shell.top, 0, "and back up");
    d.shell.hot = Some(3);
    assert!(matches!(d.wheel(R, view, -WHEEL_ROWS), Event::None));
    assert_eq!(d.shell.hot, Some(3), "no scroll keeps it");
    assert!(matches!(
        d.wheel(R, Some(Hit::Accept), WHEEL_ROWS),
        Event::None
    ));
    assert!(matches!(d.wheel(R, None, WHEEL_ROWS), Event::None));

    let on_type = Some(Hit::FileType(combo::Hit::Field));
    assert!(
        matches!(d.wheel(R, on_type, WHEEL_ROWS), Event::None),
        "an unfocused Files of type ignores the wheel"
    );
    d.click(R, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    assert!(matches!(d.wheel(R, view, WHEEL_ROWS), Event::Redraw));
    assert_eq!(
        d.filetype.top, WHEEL_ROWS as usize,
        "the open list scrolled"
    );
    assert_eq!(d.shell.top, 0, "the view under the pointer stayed");
    assert_eq!(d.filetype.selected, 0, "scrolling picks nothing");

    d.click(R, Some(Hit::FileType(combo::Hit::Drop)), Mods::default());
    assert!(d.filetype.open.is_none());
    assert!(matches!(
        d.wheel(R, on_type, WHEEL_ROWS),
        Event::FilterChanged(1)
    ));
    assert!(matches!(d.wheel(R, on_type, -1), Event::None));
    assert!(matches!(d.wheel(R, on_type, 1), Event::None));
    assert!(matches!(
        d.wheel(R, on_type, -2 * WHEEL_ROWS),
        Event::FilterChanged(0)
    ));
}

#[test]
fn the_rows_of_a_notch_over_look_in_do_not_count_over_files_of_type() {
    let mut d = multi(DlgMode::Open, false);
    let on_type = Some(Hit::FileType(combo::Hit::Field));
    let look_in = Some(Hit::LookIn(combo::Hit::Field));
    d.focus = Focus::LookIn;
    assert!(matches!(d.wheel(R, look_in, 2), Event::None));
    d.focus = Focus::FileType;
    assert!(matches!(d.wheel(R, on_type, 1), Event::None));
    assert!(matches!(d.wheel(R, on_type, 2), Event::FilterChanged(1)));
}

#[test]
fn hits_on_an_unchanged_dialog_lay_the_shell_view_out_once() {
    let t = text();
    let px = Theme::default().fonts.size_px;
    let mut d = sample();
    d.set_listing(folder(
        1,
        None,
        (0..20_000).map(|i| file(&format!("f{i}.txt"))).collect(),
    ));
    let before = shellview::LAYOUTS.get();
    let body = d.layout(&t, px, R, &d.drawn.0.get()).shell.body;
    for i in 0..100 {
        d.hit(&t, px, R, body.x + i % body.width, body.y + body.height / 2);
    }
    assert_eq!(
        shellview::LAYOUTS.get() - before,
        1,
        "100 hits lay the view out once"
    );
    d.shell.top = 1;
    d.hit(&t, px, R, body.x, body.y);
    assert_eq!(
        shellview::LAYOUTS.get() - before,
        2,
        "a scroll lays it out again"
    );
}

#[test]
fn a_relist_of_the_folder_shown_keeps_the_selection_rename_and_scroll_by_name() {
    let mut d = multi(DlgMode::Open, true);
    d.shell.set_mode(Mode::Details);
    d.click(R, entry_hit(1), Mods::default());
    d.click(R, entry_hit(3), CTRL);
    d.shell.edit = Some((3, TextEdit::rename("c.txt", false)));
    d.shell.top = 1;
    d.set_listing(folder(
        1,
        None,
        vec![file("0.txt"), dir("sub"), file("a.txt"), file("c.txt")],
    ));
    let picked: Vec<&str> = d.selected().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(picked, ["a.txt", "c.txt"], "b.txt left, the rest kept");
    let name = |i: Option<usize>| i.map(|i| d.entries()[i].name.as_str());
    assert_eq!(name(d.shell.selection.focus), Some("c.txt"));
    assert_eq!(name(d.shell.selection.anchor), Some("c.txt"));
    assert_eq!(name(d.shell.edit.as_ref().map(|(i, _)| *i)), Some("c.txt"));
    assert_eq!(
        d.shell.top, 0,
        "the scroll is clamped to the shorter listing"
    );

    assert_eq!(d.file_name(), "\"c.txt\" \"a.txt\"");
    d.set_listing(folder(1, None, vec![dir("sub"), file("a.txt")]));
    assert!(d.shell.edit.is_none(), "the entry being renamed left");
    assert_eq!(d.file_name(), "a.txt", "File name loses the name that left");
    let picked: Vec<&str> = d.selected().iter().map(|e| e.name.as_str()).collect();
    assert_eq!(picked, ["a.txt"]);
    assert_eq!(
        d.shell
            .selection
            .focus
            .map(|i| d.entries()[i].name.as_str()),
        Some("sub"),
        "the list holding the keyboard is back on its first entry"
    );
}

#[test]
fn another_folder_starts_on_its_first_entry() {
    let mut d = multi(DlgMode::Open, false);
    d.click(R, entry_hit(2), Mods::default());
    d.shell.edit = Some((2, TextEdit::rename("b.txt", false)));
    d.set_listing(folder(2, Some(1), vec![file("b.txt"), file("x.txt")]));
    assert_eq!(d.shell.selection.set, [0].into());
    assert!(d.shell.edit.is_none());
}

/// A hit after a folder change, before the next draw, lands on the entry that draw puts there:
/// the hit fits List's columns to the new names itself.
#[test]
fn a_hit_before_the_next_draw_lands_on_the_column_drawn() {
    let (t, theme) = (text(), Theme::default());
    let p = classic_paint(&theme.colors, 1);
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    let mut d = multi(DlgMode::Open, false);
    let short = (0..40).map(|i| file(&format!("{i}.txt"))).collect();
    d.set_listing(folder(1, None, short));
    d.draw(&mut c, &t, &p, R, 11);
    let cm = d.drawn.0.get();
    let before = d.shell_layout(R, &cm);
    let long = (0..40)
        .map(|i| file(&format!("a much longer name of file {i}.txt")))
        .collect();
    d.set_listing(folder(2, None, long));
    let undrawn = d.clone();
    d.draw(&mut c, &t, &p, R, 11);
    let drawn = d.shell_layout(R, &cm);
    assert!(drawn.cells[0].width > 2 * before.cells[0].width);
    let on_name = |cell: &Rect| (cell.x + shellview::ICON_PX + 6, cell.y + cell.height / 2);
    let shown = (drawn.cells.iter().enumerate()).filter(|(_, cell)| {
        let (x, y) = on_name(cell);
        drawn.body.contains(x, y)
    });
    let mut n = 0;
    for (i, cell) in shown {
        let (x, y) = on_name(cell);
        assert_eq!(undrawn.hit(&t, 11, R, x, y), entry_hit(i), "entry {i}");
        n += 1;
    }
    assert!(n > 10, "{n} entries shown");
}

fn long_names(n: usize) -> Vec<shellview::Entry> {
    (0..n)
        .map(|i| {
            file(&format!(
                "a much longer name of a file kept in this folder {i:03}.txt"
            ))
        })
        .collect()
}

/// A re-list with one new file keeps a List view scrolled right where it was: its columns stay
/// fitted to the names, the new one measured without a draw.
#[test]
fn a_relist_keeps_a_list_view_scrolled_right() {
    let t = text();
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(1, None, long_names(80)));
    let cm = d.drawn.0.get();
    let lay = d.layout(&t, 11, R, &cm).shell;
    let end = lay.content.0 - lay.body.width;
    let fixed = shellview::layout(&d.shell, lay.frame, &cm);
    assert!(
        fixed.content.0 - fixed.body.width < end,
        "the names outgrow 196 px"
    );
    d.shell.left = end;
    let mut more = long_names(80);
    more.push(file(
        "a much longer name of a file kept in this folder 080.txt",
    ));
    d.set_listing(folder(1, None, more));
    assert_eq!(d.shell.left, end);
}

/// A name the host made, expected with its rename box, is scrolled into view in the fitted
/// columns the next layout draws.
#[test]
fn an_expected_rename_shows_in_the_fitted_columns() {
    let t = text();
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(1, None, long_names(80)));
    let cm = d.drawn.0.get();
    d.layout(&t, 11, R, &cm);
    d.expect("zz new name.txt", true);
    let mut more = long_names(80);
    more.push(file("zz new name.txt"));
    d.set_listing(folder(1, None, more));
    let (i, _) = d.shell.edit.clone().expect("the rename box opens");
    let lay = d.layout(&t, 11, R, &cm).shell;
    let cell = lay.cells[i];
    assert!(lay.hscroll.is_some() && d.shell.left > 0);
    assert!(
        lay.body.x <= cell.x && cell.right() <= lay.body.right(),
        "{cell:?} in {:?}",
        lay.body
    );
}

/// `d` in Details, and the point on Name's divider as `hit` finds it at `px`.
fn name_divider(d: &mut FileDlg, text: &TextRenderer, px: u32, r: Rect) -> (i32, i32) {
    d.shell.set_mode(Mode::Details);
    let at = divider_at(d, r);
    let divider = Some(Hit::Shell(shellview::Hit::Divider(0)));
    assert_eq!(d.hit(text, px, r, at.0, at.1), divider);
    at
}

/// A press on Name's divider sizes Name as the pointer drags, with the column arrow over the
/// divider and through the drag. Esc puts the press's width back and the dialog stays open; a
/// drag that ends with the release keeps its width. A divider press sorts nothing.
#[test]
fn a_divider_drag_sizes_its_column_and_esc_puts_it_back() {
    let text = text();
    let mut d = multi(DlgMode::Open, false);
    let (x, y) = name_divider(&mut d, &text, 11, R);
    let (width, sort) = (d.shell.columns[0].width, d.shell.sort);
    let hit = d.hit(&text, 11, R, x, y);
    assert_eq!(d.shape(hit), Shape::ColResize);

    d.click_at(R, hit, Mods::default(), (x, y));
    assert!(matches!(d.motion(&text, 11, R, x + 30, y), Event::Redraw));
    assert_eq!(d.shell.columns[0].width, width + 30);
    let row = d.hit(&text, 11, R, x + 30, y + 40);
    assert_eq!(
        d.shape(row),
        Shape::ColResize,
        "the arrow stays through the drag"
    );
    let esc = d.key(R, form::Key::Escape, None, Mods::default());
    assert!(matches!(esc, Event::Redraw), "Esc ends the drag: {esc:?}");
    assert_eq!(d.shell.columns[0].width, width);
    d.motion(&text, 11, R, x + 60, y);
    assert_eq!(d.shell.columns[0].width, width, "the drag is over");
    d.release();

    d.click_at(R, hit, Mods::default(), (x, y));
    d.motion(&text, 11, R, x - 20, y);
    d.release();
    assert_eq!(d.shell.columns[0].width, width - 20);
    d.motion(&text, 11, R, x + 40, y);
    assert_eq!(
        d.shell.columns[0].width,
        width - 20,
        "the release ended the drag"
    );
    assert_eq!(d.shell.sort, sort);
}

/// A double-click on Name's divider fits Name to its title and cells, and the second press,
/// held and moved, drags on from the fitted width.
#[test]
fn a_divider_double_click_fits_its_column_and_the_held_press_still_drags() {
    let text = text();
    let mut d = multi(DlgMode::Open, false);
    d.set_listing(folder(1, None, long_names(3)));
    let (x, y) = name_divider(&mut d, &text, 11, R);
    let mut fitted = d.shell.clone();
    let p = Theme::default();
    let u = crate::theme::TextUnits::ONE;
    assert!(shellview::fit_column(
        &mut fitted,
        0,
        &text,
        &p.paint(),
        11,
        u
    ));
    let fit = fitted.columns[0].width;
    let hit = d.hit(&text, 11, R, x, y);

    d.click_at(R, hit, Mods::default(), (x, y));
    d.release();
    let ev = d.double_click(&text, 11, R, hit, (x, y));
    assert!(matches!(ev, Event::Redraw), "{ev:?}");
    assert_eq!(d.shell.columns[0].width, fit);
    d.motion(&text, 11, R, x + 30, y);
    assert_eq!(d.shell.columns[0].width, fit + 30);
    d.release();
    assert_eq!(d.shell.columns[0].width, fit + 30);
}

/// Esc with a column title held lets go of it with no sort, and the dialog stays open. The
/// release on the title it was pressed on sorts; one after the pointer left the title does not.
#[test]
fn esc_lets_go_of_a_held_column_title_and_the_dialog_stays_open() {
    let mut d = multi(DlgMode::Open, false);
    d.shell.set_mode(Mode::Details);
    let size = Some(Hit::Shell(shellview::Hit::Header(1)));
    d.click(R, size, Mods::default());
    let esc = d.key(R, form::Key::Escape, None, Mods::default());
    assert!(
        matches!(esc, Event::Redraw),
        "Esc lets go of the title: {esc:?}"
    );
    assert!(!d.shell.header.holding());
    d.release();
    assert_eq!(d.shell.sort, Some((0, true)), "no sort after Esc");

    d.click(R, size, Mods::default());
    d.hover(entry_hit(0));
    d.release();
    assert_eq!(d.shell.sort, Some((0, true)), "released off the title");

    d.click(R, size, Mods::default());
    d.release();
    assert_eq!(d.shell.sort, Some((1, true)));
}
