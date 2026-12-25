//! One file per control, each painting its own atlas of parts from Blue's palette.

mod button;
pub(super) mod calendar;
mod checkbox;
mod combodrop;
mod explorerbar;
mod field;
mod groupbox;
mod header;
mod help;
mod placesbar;
mod progress;
mod radio;
mod rebar;
mod scrollbar;
mod sizebox;
mod spin;
mod statusbar;
mod tab;
pub(super) mod taskpane;
pub(super) mod toolbar;
mod tooltip;
mod trackbar;

use crate::blue::Tone;
use crate::metrics::{
    AddressMetrics, BarMetrics, MenuBarMetrics, MenuTitles, PlacesMetrics, RebarMetrics,
    TaskMetrics, ToolbarMetrics,
};
use crate::style::{Part, PartImage, State};
use crate::theme::Color;

/// A control module's parts and the painter that draws them together at a scale.
pub(super) type Group = (&'static [Part], fn(Tone, i32) -> Vec<(Part, PartImage)>);

pub(super) fn choices(v: Tone, side: i32, d: i32) -> Vec<(Part, PartImage)> {
    vec![(Part::CheckBox, checkbox::sided(v, side, d)), (Part::Radio, radio::sided(v, side, d))]
}

/// Each control module whose parts are painted at their first use, in file order.
pub(super) const GROUPS: [Group; 19] = [
    (&[Part::PushButton], button::parts),
    (&[Part::CheckBox], checkbox::parts),
    (&[Part::Radio], radio::parts),
    (&[Part::GroupBox], groupbox::parts),
    (
        &[
            Part::ScrollArrowUp,
            Part::ScrollArrowDown,
            Part::ScrollArrowLeft,
            Part::ScrollArrowRight,
            Part::ScrollThumbV,
            Part::ScrollThumbH,
            Part::ScrollGripV,
            Part::ScrollGripH,
            Part::ScrollTrackV,
            Part::ScrollTrackH,
        ],
        scrollbar::parts,
    ),
    (&[Part::ComboDrop], combodrop::parts),
    (&[Part::TabItem, Part::TabPane], tab::parts),
    (&[Part::ProgressBar, Part::ProgressChunk], progress::parts),
    (
        &[Part::TrackbarTrack, Part::TrackbarThumb, Part::TrackbarTrackV, Part::TrackbarThumbV],
        trackbar::parts,
    ),
    (&[Part::SpinUp, Part::SpinDown], spin::parts),
    (&[Part::HelpButton], help::parts),
    (&[Part::SizeBox], sizebox::parts),
    (&[Part::ToolbarButton, Part::ToolbarDrop, Part::ToolbarSeparator], toolbar::parts),
    (&[Part::Rebar, Part::RebarBand], rebar::parts),
    (&[Part::HeaderItem, Part::HeaderFiller, Part::HeaderSortArrow], header::parts),
    (&[Part::StatusBar, Part::StatusPane], statusbar::parts),
    (
        &[
            Part::TaskPane,
            Part::TaskGroupHeader,
            Part::TaskGroupBody,
            Part::TaskCollapse,
            Part::TaskExpand,
            Part::TaskCollapseMark,
            Part::TaskExpandMark,
        ],
        taskpane::parts,
    ),
    (&[Part::ExplorerBarHeader, Part::ExplorerBarClose], explorerbar::parts),
    (&[Part::PlacesBar, Part::PlacesTile], placesbar::parts),
];

pub(super) fn help_sized(v: Tone, scale: i32, side: i32) -> Vec<(Part, PartImage)> {
    help::parts_sized(v, scale, side)
}

pub(super) fn bar_close_sized(v: Tone, scale: i32, w: i32, h: i32) -> PartImage {
    explorerbar::close_sized(v, scale, w, h)
}

/// The parts cheap enough to paint with the style; which ones depends on the variant.
pub(super) fn eager(v: Tone) -> Vec<(Part, PartImage)> {
    let mut parts = field::parts(v);
    parts.extend(calendar::parts(v));
    parts.extend(tooltip::parts(v));
    parts
}

pub(super) fn inks(v: Tone) -> Vec<(Part, State, Color)> {
    let mut inks = taskpane::inks(v);
    inks.extend(rebar::inks(v));
    inks
}

pub(super) fn task_metrics(v: Tone) -> TaskMetrics {
    taskpane::metrics(v)
}

pub(super) fn bar_metrics() -> BarMetrics {
    explorerbar::metrics()
}

pub(super) fn rebar_metrics(v: Tone) -> RebarMetrics {
    rebar::metrics(v)
}

pub(super) fn toolbar_metrics() -> ToolbarMetrics {
    toolbar::metrics()
}

pub(super) fn places_metrics() -> PlacesMetrics {
    placesbar::metrics()
}

pub(super) fn address_metrics() -> AddressMetrics {
    AddressMetrics { go_w: 55, go_frame_x: 2 }
}

/// A window's own bar is 19 px of titles from its left edge over a row of `window`. A bar in a
/// rebar band (Explorer's) keeps Classic's first frame, 2 px in and a pixel down.
pub(super) fn menubar_metrics() -> MenuBarMetrics {
    MenuBarMetrics {
        plain: MenuTitles { bar_h: 20, first_x: 0, frame_y: 0, frame_h: 19, pad: 6, text_dy: 0 },
        banded: MenuTitles { bar_h: 20, first_x: 2, frame_y: 1, frame_h: 19, pad: 8, text_dy: 1 },
        line: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    #[test]
    fn each_group_paints_exactly_the_parts_it_names() {
        for v in Variant::ALL {
            for (names, paint) in GROUPS {
                let painted: Vec<Part> = paint(v.into(), 1).into_iter().map(|(p, _)| p).collect();
                assert_eq!(painted.len(), names.len(), "{v:?} {names:?}");
                assert!(names.iter().all(|p| painted.contains(p)), "{v:?} {names:?}");
            }
        }
    }

    #[test]
    fn every_blue_control_pins_its_parts_at_scale_1_and_2() {
        let mut fields = Vec::new();
        for v in Tone::ALL {
            for (part, img) in eager(v) {
                fields.push((format!("{v:?} {part:?}"), crate::pins::fnv(&img.atlas)));
            }
        }
        std::thread::scope(|s| {
            for (names, paint) in GROUPS {
                // These pin each frame beside their painter.
                if matches!(names[0], Part::TabItem | Part::SpinUp | Part::HelpButton) {
                    continue;
                }
                s.spawn(move || {
                    let mut got = Vec::new();
                    for v in Tone::ALL {
                        for d in [1, 2] {
                            for (part, img) in paint(v, d) {
                                let key = match names {
                                    [_] => format!("{v:?} {d}"),
                                    _ => format!("{v:?} {part:?} {d}"),
                                };
                                got.push((key, crate::pins::fnv(&img.atlas)));
                            }
                        }
                    }
                    crate::pins::check(&format!("blue/controls/{:?}", names[0]), &got);
                });
            }
        });
        crate::pins::check("blue/controls/fields", &fields);
    }

    #[test]
    fn a_greyed_label_inks_each_variants_own_grey() {
        use crate::style::State;
        for v in Variant::ALL {
            let st = crate::blue::style_for(v);
            for part in [Part::PushButton, Part::CheckBox, Part::Radio] {
                assert_eq!(
                    st.text_color(part, State::Disabled),
                    Some(v.scheme().inks.greyed_label),
                    "{v:?} {part:?}"
                );
            }
        }
    }
}
