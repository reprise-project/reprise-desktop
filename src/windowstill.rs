//! A still of one window alone over transparency for the open and close animations; the frame's glass is left out
//! (`windowanim` lays a live backdrop under it).

use reprisescene::{TreeId, View};
use smithay::backend::renderer::gles::GlesTexture;
use smithay::utils::Rectangle;

use crate::compositor::State;
use crate::offscreen::Target;
use crate::raster::Rect;
use crate::window::WindowId;

/// A picture of one window alone, covering `rect` (layout coordinates,
/// the frame plus room for its shadow; see [`cut_to_outputs`]).
pub struct Still {
    pub texture: GlesTexture,
    pub rect: Rect,
}

pub fn still_rect(f: Rect) -> Rect {
    let m = reprisekit::glass::shadow::shadow(true).margins;
    Rect::new(
        f.x - m.left,
        f.y - m.top,
        f.width + m.left + m.right,
        f.height + m.top + m.bottom,
    )
}

/// `rect` whole when it is no larger than the `outputs` (layout boxes) it touches, each with room
/// for a shadow, else cut to them: a client may claim a frame far larger than any screen. Empty
/// when it touches none.
pub fn cut_to_outputs(rect: Rect, outputs: &[Rect]) -> Rect {
    let Some(room) = (outputs.iter())
        .filter(|o| o.intersects(rect))
        .map(|&o| still_rect(o))
        .reduce(|a, b| a.union(&b))
    else {
        return Rect::default();
    };
    if rect.width <= room.width && rect.height <= room.height {
        rect
    } else {
        room.intersect(&rect)
    }
}

impl State {
    /// Where a still of `w` goes: its tree, the layout rect pictured (the
    /// frame and its shadow, through [`cut_to_outputs`]) and the
    /// sharpest scale of those screens. None when that rect is empty.
    pub fn still_place(&self, w: WindowId) -> Option<(TreeId, Rect, f64)> {
        let (tree, f) = self.win(w).map(|x| (x.tree, x.frame_rect()))?;
        if f.is_empty() {
            return None;
        }
        let full = still_rect(f);
        let outputs: Vec<_> = (self.scene.outputs().iter())
            .map(|o| (self.layout_box(Some(o)), o))
            .filter(|(b, _)| b.intersects(full))
            .collect();
        let boxes: Vec<Rect> = outputs.iter().map(|(b, _)| *b).collect();
        let rect = cut_to_outputs(full, &boxes);
        if rect.is_empty() {
            return None;
        }
        let scale = (outputs.iter())
            .map(|(_, o)| o.current_scale().fractional_scale())
            .fold(1.0f64, f64::max);
        Some((tree, rect, scale))
    }

    /// Render `w` (shadow, frame, client, subsurfaces, popups) alone, shown
    /// or hidden, over [`State::still_place`]; at an unmap the client's last
    /// buffers are still there, so a closing window is pictured as it was.
    /// None when the window is off the screens or the render fails.
    pub fn window_still(&mut self, w: WindowId) -> Option<Still> {
        let (tree, rect, scale) = self.still_place(w)?;
        let texture = self.tree_still(tree, rect, scale, false)?;
        Some(Still { texture, rect })
    }

    /// Render `tree` alone over `rect` (layout coordinates) at `scale`,
    /// shown or hidden, into a texture cleared to transparent, or with
    /// `desktop` to the desktop's background colour; the glass is left out.
    /// None when the render fails.
    pub fn tree_still(
        &mut self,
        tree: TreeId,
        rect: Rect,
        scale: f64,
        desktop: bool,
    ) -> Option<GlesTexture> {
        let mut target = self.tree_target(rect, scale, desktop)?;
        self.tree_render(tree, rect, scale, &mut target)?;
        Some(target.into_texture())
    }

    /// A texture for [`State::tree_render`] over `rect` (layout
    /// coordinates) at `scale`, cleared to transparent, or with `desktop`
    /// to the desktop's background colour. None when it cannot be made.
    pub fn tree_target(&mut self, rect: Rect, scale: f64, desktop: bool) -> Option<Target> {
        let clear = desktop.then(|| crate::render::clear_color(&self.config.theme.colors));
        let size = crate::offscreen::physical_size((rect.width, rect.height).into(), scale);
        let renderer = &mut self.backend.as_mut()?.renderer;
        match Target::new(renderer, size, scale) {
            Ok(t) => Some(match clear {
                Some(c) => t.clear_to(c),
                None => t,
            }),
            Err(e) => {
                log::warn!("window still: {e}");
                None
            }
        }
    }

    /// Render `tree` alone over `rect` (layout coordinates) at `scale`,
    /// shown or hidden, into `target`, made by [`State::tree_target`] for
    /// the same `rect` and `scale`; the glass is left out. Only what changed
    /// since the target's last render is drawn: whether anything was. None
    /// when the render fails.
    pub fn tree_render(
        &mut self,
        tree: TreeId,
        rect: Rect,
        scale: f64,
        target: &mut Target,
    ) -> Option<bool> {
        let output = (self.scene.outputs().iter())
            .find(|o| !self.layout_box(Some(o)).intersect(&rect).is_empty())
            .or_else(|| self.scene.outputs().first())
            .cloned();
        let State {
            backend,
            scene,
            glass,
            config,
            ..
        } = self;
        let renderer = &mut backend.as_mut()?.renderer;
        (crate::gpufence::ready(renderer))
            .map_err(|e| log::warn!("window still: {e}"))
            .ok()?;
        // No glass in the picture: it would blur the transparency it is
        // drawn over.
        if let Some(o) = &output {
            let settings = reprisekit::glass::Settings {
                transparency: false,
                ..config.glass
            };
            glass.begin(
                o,
                settings,
                reprisefx::Quality::default(),
                crate::glass::Hold::No,
            );
        }
        let view = View::new(
            Rectangle::new((rect.x, rect.y).into(), (rect.width, rect.height).into()),
            scale,
        );
        let elements = scene.render_elements_of(renderer, tree, &view);
        match target.render(renderer, &elements) {
            Ok(damage) => Some(!damage.is_empty()),
            Err(e) => {
                log::warn!("window still: {e}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_frame_picture_fits_its_output() {
        let output = Rect::new(0, 0, 1920, 1080);
        let room = still_rect(output);
        let cut = cut_to_outputs(still_rect(Rect::new(0, 0, 32767, 32767)), &[output]);
        assert_eq!(cut, room, "the output with room for a shadow");
    }

    #[test]
    fn a_picture_keeps_the_parts_on_each_output_it_touches_and_drops_the_others() {
        let left = Rect::new(0, 0, 1920, 1080);
        let right = Rect::new(1920, 0, 1280, 1024);
        let away = Rect::new(5000, 0, 800, 600);
        let rect = still_rect(Rect::new(1700, 100, 400, 300));
        assert_eq!(cut_to_outputs(rect, &[left, right, away]), rect);
        let wide = still_rect(Rect::new(-100, 500, 4000, 300));
        let cut = cut_to_outputs(wide, &[left, right, away]);
        let room = still_rect(left).union(&still_rect(right));
        assert_eq!(cut, wide.intersect(&room));
    }

    #[test]
    fn a_window_half_off_its_output_is_pictured_whole() {
        let output = Rect::new(0, 0, 1920, 1080);
        let rect = still_rect(Rect::new(-800, 100, 1000, 700));
        assert_eq!(cut_to_outputs(rect, &[output]), rect);
    }

    #[test]
    fn a_picture_off_every_output_is_empty() {
        let rect = still_rect(Rect::new(3000, 3000, 300, 200));
        assert!(cut_to_outputs(rect, &[Rect::new(0, 0, 1920, 1080)]).is_empty());
    }
}
