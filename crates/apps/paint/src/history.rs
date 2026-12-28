//! Undo and redo: a step keeps the pixels its side of the change has and the picture lacks, and
//! undo and redo swap the two. A [`Reversible`] change keeps none. Past [`DEPTH`] steps or the
//! budget the oldest go; the newest stays.

use crate::bitmap::Bitmap;
use repriseapp::picture::{Effect, WORK_CAP};
use reprisefs::orient::Orient;
use reprisefs::sysinfo::mem_total;
use reprisekit::raster::Rect;

pub const DEPTH: usize = 50;

/// A change of the whole picture that another one takes back bit by bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reversible {
    Invert,
    Turn(Orient),
}

impl Reversible {
    pub fn of(self, img: &Bitmap) -> Bitmap {
        match self {
            Reversible::Invert => img.with_effect(Effect::Invert),
            Reversible::Turn(by) => {
                let size = (img.w as u32, img.h as u32);
                let (w, h) = by.size(size);
                Bitmap { w: w as i32, h: h as i32, px: by.apply(&img.px, size) }
            }
        }
    }

    fn back(self) -> Reversible {
        match self {
            Reversible::Invert => self,
            Reversible::Turn(by) => Reversible::Turn(by.back()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// What takes the picture to the step's side.
    Reversible(Reversible),
    /// The changed rectangle, its top-left at `at`.
    Patch { at: (i32, i32), px: Bitmap },
    /// The change was of the size too.
    Whole(Bitmap),
}

impl Step {
    fn bytes(&self) -> usize {
        match self {
            Step::Reversible(_) => 0,
            Step::Patch { px, .. } | Step::Whole(px) => px.px.len() * 4,
        }
    }

    /// The step then holds what `img` had.
    fn swap(&mut self, img: &mut Bitmap) {
        match self {
            Step::Reversible(by) => {
                *img = by.of(img);
                *by = by.back();
            }
            Step::Patch { at, px } => {
                let had = img.copy(Rect::new(at.0, at.1, px.w, px.h), 0);
                img.paste(at.0, at.1, px);
                *px = had;
            }
            Step::Whole(px) => std::mem::swap(img, px),
        }
    }
}

#[derive(Clone, Debug)]
pub struct History {
    /// Each with the [`History::at`] of the picture it leads to.
    undo: Vec<(u64, Step)>,
    redo: Vec<(u64, Step)>,
    at: u64,
    recorded: u64,
    /// Bytes of pixels the steps may hold together.
    budget: usize,
}

impl Default for History {
    fn default() -> History {
        // Fits beside the largest picture that Paint opens and what an effect may work in.
        let budget = mem_total().map_or(WORK_CAP, |m| (m / 8).min(WORK_CAP));
        History { undo: Vec::new(), redo: Vec::new(), at: 0, recorded: 0, budget: budget as usize }
    }
}

impl History {
    /// `by` is set when it made all of `after` from `before`. False when the two are the same.
    pub fn record(&mut self, before: Bitmap, after: &Bitmap, by: Option<Reversible>) -> bool {
        let step = if let Some(by) = by {
            if before == *after {
                return false;
            }
            Step::Reversible(by.back())
        } else if (before.w, before.h) != (after.w, after.h) {
            Step::Whole(before)
        } else {
            let Some(r) = before.differing(after) else {
                return false;
            };
            Step::Patch { at: (r.x, r.y), px: before.copy(r, 0) }
        };
        self.redo.clear();
        self.undo.push((self.at, step));
        self.recorded += 1;
        self.at = self.recorded;
        let mut total: usize = self.undo.iter().map(|(_, step)| step.bytes()).sum();
        while self.undo.len() > 1 && (self.undo.len() > DEPTH || total > self.budget) {
            total -= self.undo.remove(0).1.bytes();
        }
        true
    }

    /// Names the picture as it is now, which undo and redo find again.
    pub fn at(&self) -> u64 {
        self.at
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[cfg(test)]
    pub fn with_budget(budget: usize) -> History {
        History { budget, ..History::default() }
    }

    #[cfg(test)]
    pub fn depth(&self) -> usize {
        self.undo.len()
    }

    pub fn undo(&mut self, img: &mut Bitmap) -> bool {
        let Some((to, mut step)) = self.undo.pop() else {
            return false;
        };
        step.swap(img);
        self.redo.push((std::mem::replace(&mut self.at, to), step));
        true
    }

    pub fn redo(&mut self, img: &mut Bitmap) -> bool {
        let Some((to, mut step)) = self.redo.pop() else {
            return false;
        };
        step.swap(img);
        self.undo.push((std::mem::replace(&mut self.at, to), step));
        true
    }
}

#[cfg(test)]
fn patch_rect(h: &History) -> Option<Rect> {
    match &h.undo.last()?.1 {
        Step::Patch { at, px } => Some(Rect::new(at.0, at.1, px.w, px.h)),
        Step::Whole(_) | Step::Reversible(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::{BLACK, WHITE};

    #[test]
    fn undo_and_redo_walk_the_steps() {
        let mut img = Bitmap::new(8, 8, WHITE);
        let mut h = History::default();
        let start = img.clone();
        let before = img.clone();
        img.set(2, 3, BLACK);
        img.set(4, 5, BLACK);
        assert!(h.record(before, &img, None));
        assert_eq!(patch_rect(&h), Some(Rect::new(2, 3, 3, 3)), "only the changed box is kept");
        let drawn = img.clone();
        let grown = img.with_size(10, 4, WHITE);
        assert!(h.record(img.clone(), &grown, None));
        img = grown.clone();
        assert!(h.undo(&mut img));
        assert_eq!(img, drawn);
        assert!(h.undo(&mut img));
        assert_eq!(img, start);
        assert!(!h.undo(&mut img));
        assert!(h.redo(&mut img));
        assert_eq!(img, drawn);
        assert!(h.redo(&mut img));
        assert_eq!(img, grown);
        assert!(!h.record(img.clone(), &img, None));
    }

    #[test]
    fn a_new_step_drops_the_redo_steps() {
        let mut img = Bitmap::new(4, 4, WHITE);
        let mut h = History::default();
        let b = img.clone();
        img.set(0, 0, BLACK);
        h.record(b, &img, None);
        h.undo(&mut img);
        let b = img.clone();
        img.set(1, 1, BLACK);
        h.record(b, &img, None);
        assert!(!h.can_redo());
    }

    #[test]
    fn steps_past_the_depth_drop_the_oldest() {
        let mut img = Bitmap::new(4, 4, WHITE);
        let mut h = History::default();
        for i in 0..DEPTH + 5 {
            let b = img.clone();
            img.set(0, 0, i as u32 | BLACK);
            h.record(b, &img, None);
        }
        assert_eq!(h.depth(), DEPTH);
    }

    #[test]
    fn steps_past_the_budget_drop_the_oldest_and_one_always_stays() {
        let (white, black) = (Bitmap::new(64, 64, WHITE), Bitmap::new(64, 64, BLACK));
        for (pictures, depth) in [(3, 3), (1, 1), (0, 1)] {
            let mut h = History::with_budget(pictures * 64 * 64 * 4);
            for _ in 0..2 {
                h.record(white.clone(), &black, None);
                h.record(black.clone(), &white, None);
            }
            assert_eq!(h.depth(), depth, "a budget of {pictures} pictures");
        }
    }
}
