//! Welcome's pages in each look.

use crate::interfaces;
use crate::layout::{dialog, named_rows};
use reprisekit::art::userpic;
use reprisekit::controls::listbox::ListBox;
use reprisekit::controls::welcome::{self, Face, Link, Page, Picks, Wallpapers, Welcome};
use reprisekit::controls::wizard;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;

pub fn render(s: i32) -> Canvas {
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass]
        .map(|look| (format!("{look:?}"), super::cued(interfaces::theme_for(look))));
    // Offering an import takes its button off the last page.
    let mut pages = Page::ALL;
    pages.rotate_left(1);
    named_rows(s, 70, &looks, |theme, text| {
        let interface = interfaces::interface_of(theme);
        let picks = Picks { interface, dark: false, text_size: 100, wallpaper: None };
        let links = vec![Link { id: "settings", label: "Open &Settings".into() }];
        let sample = super::cued(reprisekit::interfaces::theme_for(interface));
        let mut wiz = Welcome::new(picks, sample, links, text, theme);
        let rows = ["(None)", "Tarn (blue)", "Flow (glass color)"];
        wiz.set_wallpapers(Wallpapers {
            list: ListBox::new(rows.iter().map(|r| r.to_string()).collect(), Some(1)),
            icons: vec![None; rows.len()],
            values: vec![String::new(); rows.len()],
        });
        wiz.set_face(Face::Stock(userpic::ALL[1]), theme);
        let one = |page| {
            match page {
                Page::Import => {
                    let link = Link { id: "import", label: "&Import from Another Desktop".into() };
                    wiz.offer_import(link, "GNOME".into(), true, text, theme);
                }
                page => wiz.go(page, text, theme),
            }
            dialog(theme, theme.text.size(welcome::CLIENT), |c, p, px| {
                wizard::draw(c, text, p, &wiz.wizard, px);
            })
        };
        pages.into_iter().map(one).collect()
    })
}
