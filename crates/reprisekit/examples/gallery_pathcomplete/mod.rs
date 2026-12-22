//! A path box completing `~/Do` in each interface, the second match lit, written to
//! `target/reprisekit-gallery-path-complete@<scale>.png`, and Run's box completing it on its
//! form, written to `target/reprisekit-gallery-run-box@<scale>.png`, and a search box's terms
//! list after `kind:`, written to `target/reprisekit-gallery-search-terms@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::combo::Combo;
use reprisekit::controls::dlgtemplate::{self, FIELD_IDS, Field, Fields, Template};
use reprisekit::controls::droplist;
use reprisekit::controls::form::{self, Key as FormKey};
use reprisekit::controls::pathcomplete::{self, Entry, Key, PathComplete, Scope};
use reprisekit::controls::searchterms::{SearchTerms, TermKey, TermValue};
use reprisekit::interface::Interface;
use reprisekit::look::widgets::{Interaction, draw_edit_field, draw_edit_text};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{Caret, EditKey, TextEdit};
use reprisekit::theme::FontConfig;

const W: i32 = 240;
const H: i32 = 130;

pub fn render(scale: i32) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let mut c = Canvas::new((W * looks.len() as i32 * scale) as u32, (H * scale) as u32);
    for (i, look) in looks.into_iter().enumerate() {
        let theme = interfaces::theme_for(look).scaled(scale);
        let mut cell = Canvas::new((W * scale) as u32, (H * scale) as u32);
        cell.fill_rect(cell.bounds(), theme.colors.button_face);
        let (mut pc, edit) = completing("~/Do");
        let p = theme.paint();
        let px = theme.fonts.size_px;
        let field = Rect::new(10, 10, 220, theme.text.len(21));
        let inner = draw_edit_field(
            &mut cell,
            &p,
            field.scaled(scale),
            theme.colors.window,
            true,
            Interaction::Idle,
        );
        draw_edit_text(&mut cell, &text, &edit, inner, px, &p, Caret::Shown, 0);
        pc.nav(&mut edit.clone(), Key::Down);
        pc.nav(&mut edit.clone(), Key::Down);
        let lay = pathcomplete::layout(&pc, field, None, &theme.controls());
        pathcomplete::draw(&pc, &mut cell, &text, &p, &lay, px);
        c.blit_canvas(i as i32 * W * scale, 0, &cell);
    }
    c
}

/// A search box holding `kind:` with its values listed, the second lit, in each interface.
pub fn render_terms(scale: i32) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let mut c = Canvas::new((W * looks.len() as i32 * scale) as u32, (H * scale) as u32);
    for (i, look) in looks.into_iter().enumerate() {
        let theme = interfaces::theme_for(look).scaled(scale);
        let mut cell = Canvas::new((W * scale) as u32, (H * scale) as u32);
        cell.fill_rect(cell.bounds(), theme.colors.button_face);
        let values = ["Folder", "Document", "Picture", "Music"].map(|v| TermValue {
            label: v.into(),
            text: v.to_lowercase(),
        });
        let mut terms = SearchTerms::new(vec![TermKey {
            label: "Kind:".into(),
            key: "kind:".into(),
            values: values.into(),
        }]);
        let mut edit = TextEdit::new("kind:", false);
        terms.follow(true, edit.text());
        for _ in 0..2 {
            terms.key(&mut edit, &FormKey::Down);
        }
        let p = theme.paint();
        let px = theme.fonts.size_px;
        let field = Rect::new(10, 10, 160, theme.text.len(21));
        let inner = draw_edit_field(
            &mut cell,
            &p,
            field.scaled(scale),
            theme.colors.window,
            true,
            Interaction::Idle,
        );
        draw_edit_text(&mut cell, &text, &edit, inner, px, &p, Caret::Shown, 0);
        let lay = droplist::layout(&terms.list, field, None, &theme.controls());
        droplist::draw(&terms.list, &mut cell, &text, &p, &lay, px);
        c.blit_canvas(i as i32 * W * scale, 0, &cell);
    }
    c
}

/// Run's box (client area) in each interface with `~/Do` typed and its folder listed.
pub fn render_run(scale: i32) -> Canvas {
    let buttons = ["OK".to_string(), "Cancel".into(), "&Browse...".into()];
    let fields = Fields {
        text: "Type the name of a program, folder, document, or Internet resource, and Reprise \
               will open it for you.",
        icon: true,
        field: true,
        buttons: &buttons,
        ..Default::default()
    };
    let cells: Vec<Canvas> = [Interface::Classic, Interface::Blue, Interface::Glass]
        .into_iter()
        .map(|look| {
            let base = interfaces::theme_for(look);
            let loaded = TextRenderer::load(&base.fonts);
            let text = loaded.for_output(scale);
            let px = base.fonts.size_px;
            let lay =
                dlgtemplate::layout_at(Template::Run, text, px, &fields, base.text, scale).client();
            let mut combo = Combo::new(&["notepad"], 0, 8);
            combo.edit = Some(TextEdit::new("", true));
            let field = Field {
                label: "&Open:".into(),
                combo,
            };
            let mut f = dlgtemplate::field_form(&lay, None, field, &buttons, 0);
            f.set_completion(FIELD_IDS[1], PathComplete::new(Scope::Shell));
            for ch in "~/Do".chars() {
                f.key(FormKey::Edit(EditKey::Insert(ch.to_string())));
            }
            if let Some((pc, edit)) = f.completion_mut()
                && let Some(want) = pc.take_want()
            {
                let (listed, _) = completing("~/Do");
                let rows = listed.rows().iter().map(|r| Entry {
                    name: r.trim_end_matches('/').into(),
                    dir: r.ends_with('/'),
                });
                pc.set_listing(edit, &want, rows.collect());
            }
            let theme = base.scaled(scale);
            let (w, h) = lay.size;
            let mut cell = Canvas::new((w * scale) as u32, (h * scale) as u32);
            cell.fill_rect(cell.bounds(), theme.colors.button_face);
            let px = theme.fonts.size_px;
            form::draw(&mut cell, text, &theme.paint(), &f, true, px);
            cell
        })
        .collect();
    let w: u32 = cells.iter().map(|c| c.width).sum();
    let h = cells.iter().map(|c| c.height).max().unwrap_or(1);
    let mut c = Canvas::new(w, h);
    let mut x = 0;
    for cell in &cells {
        c.blit_canvas(x, 0, cell);
        x += cell.width as i32;
    }
    c
}

fn completing(typed: &str) -> (PathComplete, TextEdit) {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", true);
    for ch in typed.chars() {
        pc.edit(&mut edit, EditKey::Insert(ch.to_string()));
    }
    let names = [
        ("Documents", true),
        ("Downloads", true),
        ("Docs.txt", false),
        ("Dockerfile", false),
    ];
    if let Some(want) = pc.take_want() {
        let entries = names
            .iter()
            .map(|&(name, dir)| Entry {
                name: name.into(),
                dir,
            })
            .collect();
        pc.set_listing(&mut edit, &want, entries);
    }
    (pc, edit)
}
