//! Displays that copy another (Duplicate): an output placed at another's top-left. Its layout box
//! becomes the copied one's (`reprisescene::set_copied`), so windows, the pointer and the shell see
//! a single display; when its frame differs in size it draws the copied output's frame fitted and
//! letterboxed.

use std::collections::HashMap;

use smithay::{
    backend::renderer::{
        Color32F, Renderer,
        element::{Id, Kind, texture::TextureRenderElement},
        gles::GlesRenderer,
        utils::DamageBag,
    },
    output::Output,
    utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform},
};

use crate::compositor::State;
use crate::offscreen::Target;
use crate::render::OutputElement;

/// `places` are the outputs' top-lefts, in the scene's order. Outputs sharing one copy the
/// `primary` when it is there, else the first.
pub fn sources(places: &[(i32, i32)], primary: Option<usize>) -> Vec<Option<usize>> {
    (0..places.len())
        .map(|i| {
            let same: Vec<usize> = (0..places.len()).filter(|&j| places[j] == places[i]).collect();
            let src = primary.filter(|p| same.contains(p)).unwrap_or(same[0]);
            (src != i).then_some(src)
        })
        .collect()
}

/// Both physical: as large as fits with its shape kept, centred.
pub fn fit(source: Size<i32, Physical>, target: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    if source.w <= 0 || source.h <= 0 {
        return Rectangle::from_size(target);
    }
    let f =
        (f64::from(target.w) / f64::from(source.w)).min(f64::from(target.h) / f64::from(source.h));
    let w = ((f64::from(source.w) * f).round() as i32).min(target.w);
    let h = ((f64::from(source.h) * f).round() as i32).min(target.h);
    Rectangle::new(((target.w - w) / 2, (target.h - h) / 2).into(), (w, h).into())
}

/// By the copying output's name: the copied frame, kept for its damage.
#[derive(Default)]
pub struct CopyFrames(HashMap<String, CopyFrame>);

/// A picture drawn into a texture at its own size, to be shown fitted into another.
pub struct CopyFrame {
    target: Target,
    id: Id,
    size: Size<i32, Physical>,
    scale: f64,
    clear: Color32F,
    damage: DamageBag<i32, Buffer>,
}

const DAMAGE_KEPT: usize = 8;

impl CopyFrame {
    /// Only what changed since `kept`, unless `size`, `scale` or `clear` did.
    pub fn draw(
        kept: Option<CopyFrame>,
        renderer: &mut GlesRenderer,
        picture: &[OutputElement],
        (size, scale): (Size<i32, Physical>, f64),
        clear: Color32F,
    ) -> Result<CopyFrame, String> {
        let mut frame = match kept {
            Some(f) if f.size == size && f.scale == scale && f.clear == clear => f,
            _ => CopyFrame {
                target: Target::new(renderer, size, scale)?.clear_to(clear),
                id: Id::new(),
                size,
                scale,
                clear,
                damage: DamageBag::new(DAMAGE_KEPT),
            },
        };
        match frame.target.render(renderer, picture) {
            Ok(damage) => frame.damage.add(damage),
            Err(e) => log::warn!("a picture to fit: {e}"),
        }
        Ok(frame)
    }

    /// Fitted into `own`, for a view at `scale` from `origin`.
    pub fn element(
        &self,
        renderer: &GlesRenderer,
        own: Size<i32, Physical>,
        scale: f64,
        origin: Point<i32, Physical>,
    ) -> OutputElement {
        let Size { w, h, .. } = self.size;
        let at = fit(self.size, own);
        let shown: Size<f64, Logical> =
            (f64::from(at.size.w) / scale, f64::from(at.size.h) / scale).into();
        OutputElement::Zoom(TextureRenderElement::from_texture_with_damage(
            self.id.clone(),
            renderer.context_id(),
            (at.loc - origin).to_f64(),
            self.target.texture().clone(),
            1,
            Transform::Normal,
            None,
            Some(Rectangle::from_size((f64::from(w), f64::from(h)).into())),
            Some(shown.to_i32_round()),
            Some(vec![Rectangle::from_size((w, h).into())]),
            self.damage.snapshot(),
            Kind::Unspecified,
        ))
    }
}

impl State {
    /// After the outputs are placed. Remote screens never copy.
    pub(crate) fn sync_copies(&mut self) {
        let outputs: Vec<Output> = (self.scene.outputs().iter())
            .filter(|o| !crate::virtualout::is_remote(o))
            .cloned()
            .collect();
        for o in &outputs {
            reprisescene::set_copied(o, None);
        }
        let places: Vec<(i32, i32)> =
            (outputs.iter()).map(|o| (o.current_location().x, o.current_location().y)).collect();
        let primary =
            (self.primary_name()).and_then(|p| outputs.iter().position(|o| o.name() == p));
        let mut copies = Vec::new();
        for (i, src) in sources(&places, primary).into_iter().enumerate() {
            let Some(src) = src else {
                continue;
            };
            let area = reprisescene::output_rect(&outputs[src]);
            reprisescene::set_copied(&outputs[i], Some(area));
            copies.push((outputs[i].clone(), outputs[src].clone()));
        }
        for (copy, src) in &copies {
            if !self.copies.iter().any(|(c, s)| c == copy && s == src) {
                log::info!("output {}: copies {}", copy.name(), src.name());
            }
        }
        self.copy_frames.0.retain(|name, _| copies.iter().any(|(c, _)| c.name() == *name));
        // A copy shows its source's zoom; one of its own would still slow the pointer.
        if copies.iter().any(|(copy, _)| self.magnifier.zooms(copy)) {
            self.magnifier.retain(&self.own_outputs());
            self.sync_focus_reports();
            self.sync_grey_text();
        }
        self.copies = copies;
    }

    /// Those that copy none.
    pub fn own_outputs(&self) -> Vec<Output> {
        (self.scene.outputs().iter())
            .filter(|o| reprisescene::copied(o).is_none())
            .cloned()
            .collect()
    }

    pub fn copies_of(&self, output: &Output) -> Vec<Output> {
        (self.copies.iter()).filter(|(_, s)| s == output).map(|(c, _)| c.clone()).collect()
    }

    pub fn copy_source(&self, output: &Output) -> Option<&Output> {
        (self.copies.iter()).find(|(c, _)| c == output).map(|(_, s)| s)
    }

    /// When `output`'s frame is not the copied box at its own scale, so it draws the source's frame
    /// fitted ([`elements`]).
    pub fn fitted_source(&self, output: &Output) -> Option<Output> {
        let (_, src) = self.copies.iter().find(|(c, _)| c == output)?;
        let fits = reprisescene::own_size(output) == reprisescene::output_rect(src).size;
        (!fits).then(|| src.clone())
    }
}

/// `picture`, `source`'s frame without its night light, drawn into a texture at its own size and
/// scale, then fitted onto `target`'s from `origin` under `target`'s night light.
pub fn elements(
    renderer: &mut GlesRenderer,
    frames: &mut CopyFrames,
    picture: Vec<OutputElement>,
    (source, target): (&Output, &Output),
    origin: Point<i32, Physical>,
    clear: Color32F,
) -> Vec<OutputElement> {
    let (size, own) = (reprisescene::shown_size(source), reprisescene::shown_size(target));
    let scale = source.current_scale().fractional_scale();
    let name = target.name();
    let drawn = CopyFrame::draw(frames.0.remove(&name), renderer, &picture, (size, scale), clear);
    drop(picture);
    let frame = match drawn {
        Ok(f) => f,
        Err(e) => {
            log::warn!("{name}: no copy of {}: {e}", source.name());
            return Vec::new();
        }
    };
    let shown = frame.element(renderer, own, target.current_scale().fractional_scale(), origin);
    frames.0.insert(name, frame);
    let tint = crate::nightlight::tint::element(target, origin).map(OutputElement::Tint);
    tint.into_iter().chain([shown]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::renderer::element::Element;
    use smithay::utils::Scale;

    use crate::harness::{Harness, head_at};
    use crate::render::Parts;

    fn at(h: &mut Harness, o: &Output, place: (i32, i32)) {
        scaled(h, o, place, 1.0);
    }

    fn scaled(h: &mut Harness, o: &Output, place: (i32, i32), scale: f64) {
        assert!(h.state.apply_head(o, &head_at(place, scale)));
        h.state.update_layout();
        h.dispatch();
    }

    /// DP-2 has `size`; both are placed at 0,0, as an output tool would.
    fn copied(size: (i32, i32)) -> (Harness, Output, Output) {
        let mut h = Harness::new();
        let a = h.head("DP-1", 1920, 1080);
        let b = h.head("DP-2", size.0, size.1);
        at(&mut h, &a, (0, 0));
        at(&mut h, &b, (0, 0));
        (h, a, b)
    }

    #[test]
    fn a_copy_shows_its_sources_box_with_one_taskbar() {
        let (h, a, b) = copied((1920, 1080));
        assert_eq!(h.state.layout_box(Some(&b)), h.state.layout_box(Some(&a)));
        assert_eq!(h.state.own_outputs(), std::slice::from_ref(&a));
        assert_eq!(h.state.bars.len(), 1);
        assert_eq!(h.state.fitted_source(&b), None, "same size: drawn as it is");
        assert_eq!(
            h.state.usable_area(Some(&b)),
            h.state.usable_area(Some(&a)),
            "the copy leaves room for the taskbar it shows"
        );
        assert_eq!(h.state.output_at(10.0, 10.0), Some(a));
    }

    #[test]
    fn a_locked_mirrored_pair_has_one_cover_with_the_password_field() {
        let (mut h, _, b) = copied((1920, 1080));
        crate::lockview::lock(&mut h.state);
        let shown = |h: &Harness| {
            let lock = h.state.lock.console.as_ref().expect("locked");
            (lock.covered(), lock.screens())
        };
        let one = |name: &str| (vec![name.to_string()], vec![name.to_string()]);
        assert_eq!(shown(&h), one("DP-1"));
        assert!(h.state.set_primary("DP-2"));
        assert_eq!(shown(&h), one("DP-2"));
        at(&mut h, &b, (1920, 0));
        assert_eq!(shown(&h), (vec!["DP-2".into(), "DP-1".into()], vec!["DP-2".into()]));
    }

    #[test]
    fn a_copy_that_the_config_makes_the_primary_locks_with_the_password_field() {
        let (mut h, _, _) = copied((1920, 1080));
        h.state.config.outputs = vec![crate::config::OutputConfig {
            name: "DP-2".into(),
            primary: true,
            ..Default::default()
        }];
        assert_eq!(h.state.primary_name(), Some("DP-2"));
        crate::lockview::lock(&mut h.state);
        assert_eq!(h.state.lock.console.as_ref().expect("locked").screens(), ["DP-1"]);
    }

    #[test]
    fn what_asks_an_output_for_a_scene_frame_asks_its_copies() {
        use crate::backend::Ask;
        let (mut h, a, b) = copied((1280, 1024));
        let mut asked = |o: &Output, ask: Ask| {
            crate::backend::take_asks();
            crate::backend::schedule_on(&mut h.state, std::slice::from_ref(o), ask);
            crate::backend::take_asked_outputs()
        };
        assert_eq!(asked(&a, Ask::Scene), ["DP-1", "DP-2"]);
        assert_eq!(asked(&a, Ask::Content), ["DP-1", "DP-2"]);
        assert_eq!(asked(&a, Ask::Glass), ["DP-1"]);
        assert_eq!(asked(&b, Ask::Scene), ["DP-2"]);
    }

    #[test]
    fn a_picker_the_keys_open_on_a_copy_opens_at_the_pointer_on_its_source() {
        let (mut h, _, b) = copied((1920, 1080));
        h.pointer_to(500.0, 400.0);
        h.state.key_input.last_key_input = true;
        h.state.key_input.menu_output = Some(b);
        assert_eq!(h.state.panel_anchor(), Some(crate::raster::Rect::new(500, 400, 1, 1)));
    }

    #[test]
    fn an_equal_copy_draws_directly_at_every_scale() {
        for (size, scale) in
            [((2560, 1440), 1.5), ((2256, 1504), 1.5), ((1920, 1200), 1.75), ((3840, 2160), 2.25)]
        {
            let mut h = Harness::new();
            let [a, b] = ["DP-1", "DP-2"].map(|name| {
                let o = h.head(name, size.0, size.1);
                scaled(&mut h, &o, (0, 0), scale);
                o
            });
            assert_eq!(h.state.copy_source(&b), Some(&a));
            assert_eq!(h.state.fitted_source(&b), None, "{size:?} at {scale}");
        }
    }

    #[test]
    fn the_magnifier_and_a_drag_use_the_source_when_the_copy_comes_first() {
        let (mut h, copy, own) = copy_first();
        assert_eq!(h.state.output_under(500.0, 400.0), Some(own.clone()));
        assert_eq!(h.state.output_under(5000.0, 400.0), None);
        h.pointer_to(500.0, 400.0);
        h.state.zoom(crate::magnifier::ZoomStep::In);
        assert!(h.state.magnifier.zooms(&own) && !h.state.magnifier.zooms(&copy));
    }

    #[test]
    fn a_copy_of_another_size_takes_the_copied_box_and_draws_it_fitted() {
        let (h, a, b) = copied((1280, 1024));
        assert_eq!(
            h.state.layout_box(None),
            h.state.layout_box(Some(&a)),
            "the pointer and windows see one 1920x1080 display"
        );
        assert_eq!(h.state.layout_box(Some(&b)).width, 1920);
        assert_eq!(h.state.fitted_source(&b), Some(a));
    }

    #[test]
    fn a_capture_of_a_copy_of_another_size_shows_the_fitted_frame_on_black() {
        let mut renderer = reprisefx::headless::renderer();
        let (mut h, _, b) = copied((1280, 1024));
        let mut shot = |origin: (i32, i32)| {
            let s = &mut h.state;
            let fitted = s.fitted_source(&b);
            let parts = Parts {
                scene: &s.scene,
                cursor: &s.cursor,
                cursors: &mut s.cursors,
                pointer: Point::default(),
                scanout: false,
                marks: &[],
            };
            let shown = (&b, fitted.as_ref());
            let white = Color32F::new(1.0, 1.0, 1.0, 1.0);
            let (elements, clear) = crate::capture::scene_elements(
                &mut renderer,
                &mut s.copy_frames,
                parts,
                shown,
                origin.into(),
                false,
                white,
            );
            let at: Vec<_> = (elements.iter()).map(|e| e.geometry(Scale::from(1.0))).collect();
            (at, clear)
        };
        let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        let (at, clear) = shot((0, 0));
        assert_eq!(at, [r(0, 152, 1280, 720)], "1920x1080 fitted into 1280x1024");
        assert_eq!(clear, Color32F::BLACK, "black bands");
        let (at, _) = shot((0, 100));
        assert_eq!(at, [r(0, 52, 1280, 720)], "a region from 0,100");
        let f = h.state.copy_frames.0.get_mut("DP-2").unwrap();
        let picture = f.target.read(&mut renderer).unwrap();
        assert_eq!(picture.get(100, 100), 0xffff_ffff, "the desktop's colour between the bands");
    }

    #[test]
    fn a_copy_of_another_size_wears_its_own_night_light_not_its_sources() {
        let mut renderer = reprisefx::headless::renderer();
        let (mut h, a, b) = copied((1280, 1024));
        let mut frame = |h: &mut Harness| {
            let s = &mut h.state;
            let parts = Parts {
                scene: &s.scene,
                cursor: &s.cursor,
                cursors: &mut s.cursors,
                pointer: Point::default(),
                scanout: false,
                marks: &[],
            };
            let start = (0, 0).into();
            let picture = crate::render::untinted_elements(&mut renderer, parts, &a, start, false);
            let frames = &mut s.copy_frames;
            let black = Color32F::BLACK;
            let elements = super::elements(&mut renderer, frames, picture, (&a, &b), start, black);
            let ids: Vec<_> = elements.iter().map(|e| e.id().clone()).collect();
            drop(elements);
            let f = s.copy_frames.0.get_mut("DP-2").unwrap();
            let picture = f.target.read(&mut renderer).unwrap();
            (ids, picture.get(100, 100))
        };
        let (_, plain) = frame(&mut h);
        crate::nightlight::tint::set(&a, Some([1.0, 0.5, 0.25]));
        let (ids, under_source) = frame(&mut h);
        assert_eq!(under_source, plain);
        assert_eq!(ids.len(), 1, "the fitted frame alone");
        crate::nightlight::tint::set(&b, Some([1.0, 0.5, 0.25]));
        let own = crate::nightlight::tint::element(&b, (0, 0).into()).unwrap();
        let (ids, _) = frame(&mut h);
        assert_eq!(ids.len(), 2);
        assert_eq!(&ids[0], own.id(), "the copy's own night light in front");
    }

    #[test]
    fn a_copy_shows_its_sources_zoom_and_the_colour_filter() {
        use reprisekit::colorfilter::Filter;
        let mut renderer = reprisefx::headless::renderer();
        let mut shows = |h: &mut Harness, a: &Output, b: &Output, at: (i32, i32)| {
            let s = &mut h.state;
            let parts = Parts {
                scene: &s.scene,
                cursor: &s.cursor,
                cursors: &mut s.cursors,
                pointer: Point::from((-1.0, -1.0)),
                scanout: false,
                marks: &[],
            };
            let fitted = (reprisescene::own_size(b) != reprisescene::own_size(a)).then_some(a);
            let (view, black) = (s.magnifier.zoom_of(a), Color32F::BLACK);
            let filter = crate::magnifier::filter_matrix(&s.config.accessibility);
            let of = (b, fitted.unwrap_or(b));
            let m = &mut s.magnifier;
            let mut elements =
                crate::magnifier::output_elements(m, &mut renderer, parts, of, view, black, filter);
            if fitted.is_some() {
                let (frames, start) = (&mut s.copy_frames, (0, 0).into());
                elements = super::elements(&mut renderer, frames, elements, (a, b), start, black);
            }
            let mut screen = Target::new(&mut renderer, reprisescene::shown_size(b), 1.0).unwrap();
            screen.render(&mut renderer, &elements).unwrap();
            screen.read(&mut renderer).unwrap().get(at.0, at.1)
        };
        // Both are where the source shows its 590,490, which at 2x is its 495,395.
        for (size, at) in [((1920, 1080), (590, 490)), ((1280, 1024), (393, 478))] {
            let (mut h, a, b) = copied(size);
            let root = h.state.scene.root();
            let red = h.state.scene.rect_create(root, (100, 100), [1.0, 0.0, 0.0, 1.0]);
            h.state.scene.set_position(red, 400, 300);
            h.pointer_to(400.0, 300.0);
            assert_ne!(shows(&mut h, &a, &b, at), 0xffff_0000, "{size:?}");
            h.state.zoom(crate::magnifier::ZoomStep::Toggle);
            assert_eq!(shows(&mut h, &a, &b, at), 0xffff_0000, "{size:?} zoomed");
            assert!(!h.state.magnifier.zooms(&b), "the copy keeps no zoom of its own");
            h.state.config.accessibility.color_filter = Filter::Invert;
            assert_eq!(shows(&mut h, &a, &b, at), 0xff00_ffff, "{size:?} zoomed and inverted");
        }
    }

    /// DP-1, connected first, copies the primary DP-2.
    fn copy_first() -> (Harness, Output, Output) {
        let mut h = Harness::with_toml("[[outputs]]\nname = \"DP-2\"\nprimary = true\n");
        let copy = h.head("DP-1", 1920, 1080);
        let own = h.head("DP-2", 1920, 1080);
        at(&mut h, &copy, (0, 0));
        at(&mut h, &own, (0, 0));
        assert_eq!(h.state.copy_source(&copy), Some(&own));
        assert_eq!(h.state.scene.outputs().first(), Some(&copy));
        (h, copy, own)
    }

    #[test]
    fn a_window_over_a_fullscreen_one_shows_when_the_copy_comes_first() {
        let (mut h, _, own) = copy_first();
        let (mut c, full) = h.client("show", 300, 200);
        h.state.set_fullscreen(full.id, true);
        h.roundtrip(&mut c);
        assert_eq!(h.state.fit_output(full.id), Some(own));
        let question = h.map_modal(&mut c, "show", full, (200, 100));
        let other = h.map_toplevel(&mut c, "other", 300, 200);
        for w in [question.id, other.id] {
            h.state.focus_window(w);
            h.roundtrip(&mut c);
            assert_eq!(h.state.focused, Some(w));
            let r = h.state.win(w).unwrap().frame_rect();
            let middle = (r.x + r.width / 2, r.y + r.height / 2);
            let hit = h.state.scene_hit((f64::from(middle.0), f64::from(middle.1)).into());
            assert!(
                matches!(hit, crate::input::Hit::Surface { window: Some(x), .. } if x == w),
                "{hit:?}"
            );
        }
    }

    #[test]
    fn a_copy_moved_away_shows_its_own_box_again() {
        let (mut h, a, b) = copied((1280, 1024));
        at(&mut h, &b, (1920, 0));
        assert_eq!(h.state.own_outputs(), [a, b.clone()]);
        assert_eq!(h.state.bars.len(), 2);
        assert_eq!(h.state.layout_box(Some(&b)).width, 1280);
        h.pointer_to(2500.0, 100.0);
        h.state.zoom(crate::magnifier::ZoomStep::In);
        assert!(h.state.magnifier.zooms(&b));
        at(&mut h, &b, (0, 0));
        assert!(!h.state.magnifier.any_zoomed());
    }

    #[test]
    fn outputs_at_one_top_left_copy_the_primary_else_the_first() {
        let places = [(0, 0), (0, 0), (1920, 0), (0, 0)];
        assert_eq!(sources(&places, None), [None, Some(0), None, Some(0)]);
        assert_eq!(sources(&places, Some(3)), [Some(3), Some(3), None, None]);
        assert_eq!(
            sources(&places, Some(2)),
            [None, Some(0), None, Some(0)],
            "a primary elsewhere copies nothing"
        );
        assert_eq!(sources(&[(0, 0), (1920, 0)], None), [None, None]);
    }

    #[test]
    fn a_copy_fits_the_frame_whole_and_centres_it_between_bands() {
        let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        assert_eq!(
            fit((1920, 1080).into(), (1024, 768).into()),
            r(0, 96, 1024, 576),
            "bands above and below"
        );
        assert_eq!(
            fit((1280, 1024).into(), (1920, 1080).into()),
            r(285, 0, 1350, 1080),
            "bands at the sides"
        );
        assert_eq!(fit((2560, 1440).into(), (1920, 1080).into()), r(0, 0, 1920, 1080));
    }
}
