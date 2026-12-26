//! `reprisekit::interfaces` with every theme built at the gallery's text size, so the whole gallery
//! draws at 200% for `clip_test`, and with underlined access keys. The pages take their themes here.

use reprisekit::interface::Interface;
pub use reprisekit::interfaces::*;
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;
use reprisekit::trayart::TrayArt;
use reprisekit::{blue, glass};
use std::cell::Cell;

thread_local! {
    static TEXT_SIZE: Cell<u32> = const { Cell::new(100) };
}

/// Builds this thread's gallery themes at `pct` percent text from here on.
#[cfg_attr(not(test), allow(dead_code))]
pub fn set_text_size(pct: u32) {
    TEXT_SIZE.set(pct);
}

fn sized(t: Theme) -> Theme {
    Theme { access_keys: true, ..t.with_text_size(TEXT_SIZE.get()) }
}

pub fn classic() -> Theme {
    sized(Theme::default())
}

pub fn theme_for(i: Interface) -> Theme {
    sized(reprisekit::interfaces::theme_for(i))
}

pub fn theme_with(
    i: Interface,
    variant: blue::Variant,
    dark: bool,
    glass: &glass::Settings,
) -> Theme {
    sized(reprisekit::interfaces::theme_with(i, variant, dark, glass))
}

pub fn glass(settings: &glass::Settings) -> Theme {
    sized(reprisekit::interfaces::glass(settings))
}

pub fn glass_theme(mode: glass::Mode) -> Theme {
    glass(&reprisekit::glass::in_mode(mode))
}

pub fn three_looks() -> [Theme; 3] {
    [Interface::Classic, Interface::Blue, Interface::Glass].map(theme_for)
}

pub fn every_look() -> Vec<(String, Theme)> {
    let looks = reprisekit::interfaces::every_look();
    looks.into_iter().map(|(name, t)| (name, sized(t))).collect()
}

pub fn blue_theme(v: blue::Variant) -> Theme {
    sized(reprisekit::interfaces::blue_theme(v))
}

pub fn blue_theme_in(v: blue::Variant, dark: bool) -> Theme {
    sized(reprisekit::interfaces::blue_theme_in(v, dark))
}

/// `art` as `theme`'s interface draws it in the notification area, `px` square.
pub fn tray_cell(theme: &Theme, art: TrayArt, px: i32) -> Canvas {
    tray_art(interface_of(theme), art, px)
}
