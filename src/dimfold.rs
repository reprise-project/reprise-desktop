//! A translucent colour over the whole screen (the 3D switcher's dim, the overview's shade) drawn
//! together with the wallpaper: where nothing lies between the two, the wallpaper's opaque draw
//! takes the colour in and the colour's own draw leaves that part out. Both stay elements of their
//! own, so damage and opaque regions are what they are without it.

use std::rc::Rc;

use reprisefx::DimFx;
use reprisescene::{SceneElement, View};
use smithay::{
    backend::renderer::{
        Color32F,
        element::{
            Element, Id, Kind, RenderElement,
            utils::{Relocate, RelocateRenderElement},
        },
        gles::{GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform, user_data::UserDataMap},
};

use crate::{render::OutputElement, shaders::OnNeed};

/// With more elements than this between the two they stay apart: a bound on the pieces a frame cuts.
const MOST_BETWEEN: usize = 32;

/// The shader, kept with the renderer's context.
pub fn dim_fx(renderer: &mut GlesRenderer) -> Option<DimFx> {
    let kept: Rc<OnNeed<DimFx>> = {
        let data = renderer.egl_context().user_data();
        data.insert_if_missing(Rc::<OnNeed<DimFx>>::default);
        Rc::clone(data.get().expect("inserted above"))
    };
    kept.get(renderer, "dim", DimFx::new, |e| {
        log::warn!("dim: blended over the wallpaper, the shader did not compile: {e}")
    })
}

/// Which element of a list is the colour over the wallpaper, its last one, and where the two draw
/// as one.
struct Fold {
    dim: usize,
    over: Color32F,
    /// Physical pixels from the view's top-left.
    area: Vec<Rectangle<i32, Physical>>,
}

fn fold(elements: &[SceneElement<GlesRenderer>], view: &View) -> Option<Fold> {
    let (wall, above) = elements.split_last()?;
    if !matches!(wall, SceneElement::Canvas(_) | SceneElement::Texture(_)) {
        return None;
    }
    let screen = view.pixels(view.area);
    let covers = |e: &SceneElement<GlesRenderer>| match e {
        SceneElement::Solid(s) => {
            let a = s.color().a();
            a > 0.0 && a < 1.0 && s.geometry(view.scale).contains_rect(screen)
        }
        _ => false,
    };
    let dim = above.iter().rposition(covers)?;
    let SceneElement::Solid(solid) = &above[dim] else {
        return None;
    };
    let between = &above[dim + 1..];
    // An effect reads the wallpaper under it, which must not hold the colour yet.
    if between.len() > MOST_BETWEEN || between.iter().any(Element::is_framebuffer_effect) {
        return None;
    }
    let (at, over) = (wall.geometry(view.scale).loc, solid.geometry(view.scale));
    let opaque = (wall.opaque_regions(view.scale).iter())
        .filter_map(|r| Rectangle::new(r.loc + at, r.size).intersection(over))
        .collect::<Vec<_>>();
    let covered = between.iter().map(|e| e.geometry(view.scale));
    let area = Rectangle::subtract_rects_many(opaque, covered);
    (!area.is_empty()).then(|| Fold {
        dim,
        over: solid.color(),
        area,
    })
}

/// `elements`, all of `view`'s, moved by `shift` and with the colour over the wallpaper folded.
pub fn placed(
    renderer: &mut GlesRenderer,
    elements: Vec<SceneElement<GlesRenderer>>,
    view: &View,
    shift: Point<i32, Physical>,
) -> Vec<OutputElement> {
    let fold = fold(&elements, view).and_then(|f| Some((dim_fx(renderer)?, f)));
    let last = elements.len().saturating_sub(1);
    let place = |i: usize, e: SceneElement<GlesRenderer>| match &fold {
        Some((fx, f)) if i == f.dim || i == last => {
            let at = e.geometry(view.scale).loc;
            let dimmed = Dimmed {
                inner: e,
                area: (f.area.iter())
                    .map(|r| Rectangle::new(r.loc - at, r.size))
                    .collect(),
                under: (i == last).then(|| (fx.clone(), f.over)),
            };
            let moved = RelocateRenderElement::from_element(dimmed, shift, Relocate::Relative);
            OutputElement::Dimmed(moved)
        }
        _ => {
            let moved = RelocateRenderElement::from_element(e, shift, Relocate::Relative);
            OutputElement::Scene(moved)
        }
    };
    (elements.into_iter().enumerate())
        .map(|(i, e)| place(i, e))
        .collect()
}

/// The wallpaper or the colour over it. Drawn at its own size: `area` does not follow a rescale.
pub struct Dimmed {
    inner: SceneElement<GlesRenderer>,
    /// Where the two draw as one, from the element's top-left.
    area: Vec<Rectangle<i32, Physical>>,
    /// The wallpaper's shader and the colour over it; None for the colour, which skips `area`.
    under: Option<(DimFx, Color32F)>,
}

impl Element for Dimmed {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for Dimmed {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let cut = |from: &[Rectangle<i32, Physical>], by: &[Rectangle<i32, Physical>]| {
            Rectangle::subtract_rects_many(from.iter().copied(), by.iter().copied())
        };
        let draw = |frame: &mut GlesFrame<'_, '_>, damage: &[Rectangle<i32, Physical>]| {
            RenderElement::<GlesRenderer>::draw(
                &self.inner,
                frame,
                src,
                dst,
                damage,
                opaque_regions,
                cache,
            )
        };
        let apart = cut(damage, &self.area);
        if let Some((fx, over)) = &self.under {
            let folded = cut(damage, &apart);
            if !folded.is_empty() {
                fx.draw_under(frame, *over, |frame| draw(frame, &folded))?;
            }
        }
        match apart.is_empty() {
            true => Ok(()),
            false => draw(frame, &apart),
        }
    }
}

#[cfg(test)]
mod tests {
    use smithay::backend::renderer::element::solid::SolidColorRenderElement;

    use super::*;
    use crate::{compositor::DeskScene, offscreen::Target};
    use reprisescene::{BufferId, CustomElement, RectId};

    const W: i32 = 40;
    const H: i32 = 24;

    struct Desk {
        scene: DeskScene,
        wall: BufferId,
        dim: RectId,
    }

    fn picture(w: i32, h: i32, seed: u32) -> Vec<u32> {
        (0..(w * h) as u32)
            .map(|i| 0xff00_0000 | (i.wrapping_mul(0x01_0b07) ^ seed) & 0x00ff_ffff)
            .collect()
    }

    /// A wallpaper of `w`x`h` pixels stretched over the desk, and a half black dim over all of it.
    fn desk(w: i32, h: i32) -> Desk {
        let mut scene = DeskScene::new();
        let root = scene.root();
        let wall = scene.buffer_create(root);
        scene.buffer_set_canvas(wall, &picture(w, h, 0), w, h);
        scene.buffer_set_dest_size(wall, Some((W, H).into()));
        scene.buffer_set_opaque(wall);
        let dim = scene.rect_create(root, (W, H), [0.0, 0.0, 0.0, 0.5]);
        Desk { scene, wall, dim }
    }

    fn view(scale: f64) -> View {
        View::new(Rectangle::from_size((W, H).into()), scale)
    }

    fn folded(r: &mut GlesRenderer, scene: &DeskScene) -> Option<Fold> {
        let v = view(1.0);
        fold(&scene.render_elements(r, &v), &v)
    }

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn renderer() -> Option<GlesRenderer> {
        match reprisefx::headless::renderer() {
            Ok(r) => Some(r),
            Err(e) => {
                reprisekit::pins::skipped(&e);
                None
            }
        }
    }

    #[test]
    fn a_dim_right_over_an_opaque_wallpaper_folds_whole() {
        let Some(mut r) = renderer() else { return };
        let d = desk(W, H);
        let f = folded(&mut r, &d.scene).expect("folds");
        assert_eq!((f.dim, f.area), (0, vec![rect(0, 0, W, H)]));
        assert_eq!(f.over, Color32F::new(0.0, 0.0, 0.0, 0.5));
    }

    #[test]
    fn what_lies_between_is_cut_out_and_what_lies_over_the_dim_is_not() {
        let Some(mut r) = renderer() else { return };
        let mut d = desk(W, H);
        let root = d.scene.root();
        let icon = d.scene.rect_create(root, (W, 4), [0.2, 0.0, 0.0, 1.0]);
        let f = folded(&mut r, &d.scene).expect("folds under a window");
        assert_eq!((f.dim, f.area), (1, vec![rect(0, 0, W, H)]));
        d.scene.place_below(icon, d.dim);
        let f = folded(&mut r, &d.scene).expect("folds beside an icon");
        assert_eq!((f.dim, f.area), (0, vec![rect(0, 4, W, H - 4)]));
        d.scene.rect_set_size(icon, (W, H));
        assert!(folded(&mut r, &d.scene).is_none(), "covered whole");
    }

    #[test]
    fn many_elements_between_leave_the_two_apart() {
        let Some(mut r) = renderer() else { return };
        let mut d = desk(W, H);
        let root = d.scene.root();
        for i in 0..=MOST_BETWEEN as i32 {
            assert!(folded(&mut r, &d.scene).is_some(), "{i} between");
            let icon = d.scene.rect_create(root, (1, 1), [1.0; 4]);
            d.scene.set_position(icon, i, 0);
            d.scene.place_below(icon, d.dim);
        }
        assert!(folded(&mut r, &d.scene).is_none());
    }

    #[test]
    fn only_a_translucent_colour_over_the_whole_screen_folds() {
        let Some(mut r) = renderer() else { return };
        let mut d = desk(W, H);
        d.scene.rect_set_color(d.dim, [0.0, 0.0, 0.0, 1.0]);
        assert!(folded(&mut r, &d.scene).is_none(), "opaque");
        d.scene.rect_set_color(d.dim, [0.0; 4]);
        assert!(folded(&mut r, &d.scene).is_none(), "clear");
        d.scene.rect_set_color(d.dim, [0.0, 0.0, 0.0, 0.5]);
        d.scene.rect_set_size(d.dim, (W - 1, H));
        assert!(folded(&mut r, &d.scene).is_none(), "a column short");
    }

    #[test]
    fn a_wallpaper_folds_where_it_is_opaque() {
        let Some(mut r) = renderer() else { return };
        let mut d = desk(W, H);
        d.scene.set_opacity(d.wall, 0.5);
        assert!(folded(&mut r, &d.scene).is_none(), "fading");
        d.scene.set_opacity(d.wall, 1.0);
        d.scene.buffer_set_dest_size(d.wall, Some((10, 8).into()));
        d.scene.set_position(d.wall, 15, 8);
        let f = folded(&mut r, &d.scene).expect("a centred picture");
        assert_eq!(f.area, vec![rect(15, 8, 10, 8)]);
        let root = d.scene.root();
        let colour = d.scene.rect_create(root, (W, H), [0.0, 0.5, 0.5, 1.0]);
        d.scene.lower_to_bottom(colour);
        assert!(folded(&mut r, &d.scene).is_none(), "a plain colour is last");
    }

    struct Reads(SolidColorRenderElement);

    impl Element for Reads {
        fn id(&self) -> &Id {
            self.0.id()
        }
        fn current_commit(&self) -> CommitCounter {
            self.0.current_commit()
        }
        fn src(&self) -> Rectangle<f64, Buffer> {
            self.0.src()
        }
        fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
            self.0.geometry(scale)
        }
        fn is_framebuffer_effect(&self) -> bool {
            true
        }
    }

    impl RenderElement<GlesRenderer> for Reads {
        fn draw(
            &self,
            _: &mut GlesFrame<'_, '_>,
            _: Rectangle<f64, Buffer>,
            _: Rectangle<i32, Physical>,
            _: &[Rectangle<i32, Physical>],
            _: &[Rectangle<i32, Physical>],
            _: Option<&UserDataMap>,
        ) -> Result<(), GlesError> {
            Ok(())
        }
    }

    #[test]
    fn an_effect_that_reads_the_wallpaper_keeps_the_dim_off_it() {
        let Some(mut r) = renderer() else { return };
        let d = desk(W, H);
        let mut elements = d.scene.render_elements(&mut r, &view(1.0));
        let c = CommitCounter::default();
        let at = rect(0, 0, 2, 2);
        let reads = SolidColorRenderElement::new(Id::new(), at, c, [1.0; 4], Kind::Unspecified);
        let reads = SceneElement::Custom(CustomElement::new(Reads(reads)));
        elements.insert(0, reads);
        assert!(fold(&elements, &view(1.0)).is_some(), "over the dim");
        elements.swap(0, 1);
        assert!(fold(&elements, &view(1.0)).is_none(), "under it");
    }

    /// Two pictures of one scene kept up to date, one folded and one drawn element by element.
    struct Pair {
        folded: Target,
        plain: Target,
        scale: f64,
    }

    impl Pair {
        fn new(r: &mut GlesRenderer, scale: f64) -> Pair {
            let size = crate::offscreen::physical_size((W, H).into(), scale);
            let mut target = || Target::new(r, size, scale).unwrap();
            Pair {
                folded: target(),
                plain: target(),
                scale,
            }
        }

        /// Both redraw what changed, and come out alike.
        fn check(&mut self, r: &mut GlesRenderer, scene: &DeskScene, folds: bool, what: &str) {
            let v = view(self.scale);
            let elements = scene.render_elements(r, &v);
            let plain = self.plain.render(r, &elements).unwrap();
            let elements = placed(r, elements, &v, Point::default());
            let dimmed = |e: &OutputElement| matches!(e, OutputElement::Dimmed(_));
            assert_eq!(elements.iter().any(dimmed), folds, "{what}");
            let damage = self.folded.render(r, &elements).unwrap();
            assert_eq!(damage, plain, "{what}: the damage");
            let (a, b) = (self.folded.read(r).unwrap(), self.plain.read(r).unwrap());
            for (i, (a, b)) in a.pixels.iter().zip(&b.pixels).enumerate() {
                let near = |s: u32| ((a >> s) & 0xff).abs_diff((b >> s) & 0xff) <= 1;
                assert!(
                    [0, 8, 16, 24].into_iter().all(near),
                    "{what} at {}: pixel {i} is {a:08x}, {b:08x} in two draws",
                    self.scale
                );
            }
        }
    }

    #[test]
    fn a_folded_dim_looks_as_a_blended_one_through_every_change() {
        let Some(mut r) = renderer() else { return };
        for scale in [1.0, 1.25, 2.0] {
            let r = &mut r;
            let (w, h) = (W * 2, H * 2);
            let mut d = desk(w, h);
            let mut p = Pair::new(r, scale);
            let root = d.scene.root();
            let icon = d.scene.rect_create(root, (7, 5), [0.3, 0.1, 0.0, 0.6]);
            d.scene.place_below(icon, d.dim);
            let card = d.scene.rect_create(root, (9, 9), [0.0, 0.2, 0.4, 0.5]);
            d.scene.set_position(card, 3, 3);
            d.scene.set_opacity(d.dim, 0.0);
            p.check(r, &d.scene, false, "no dim yet");
            for t in [0.1, 0.45, 1.0] {
                d.scene.set_opacity(d.dim, t);
                p.check(r, &d.scene, true, "fading in");
            }
            d.scene.set_position(card, 20, 11);
            p.check(r, &d.scene, true, "a card moves over it");
            d.scene.set_position(icon, 13, 6);
            p.check(r, &d.scene, true, "an icon moves under it");
            let mut other = picture(w, h, 0);
            other[(30 * w + 50) as usize] = 0xffff_ffff;
            d.scene.buffer_set_canvas(d.wall, &other, w, h);
            p.check(r, &d.scene, true, "a wallpaper pixel changes");
            d.scene
                .buffer_set_canvas(d.wall, &picture(W, H, 0x55_aa33), W, H);
            p.check(r, &d.scene, true, "another wallpaper");
            d.scene.rect_set_color(d.dim, [0.2, 0.1, 0.3, 0.5]);
            p.check(r, &d.scene, true, "another colour");
            d.scene.set_enabled(d.dim, false);
            p.check(r, &d.scene, false, "the dim is gone");
        }
    }
}
