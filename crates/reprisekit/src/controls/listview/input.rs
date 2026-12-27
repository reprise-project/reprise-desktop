//! The pointer and keys of a check list that sits beside a form: its host hands the list what
//! lands on it and the form the rest.

use super::{Hit, Layout, ListView, Rows};
use crate::controls::form;
use crate::controls::scrollbar::{Press, ThumbDrag};
use crate::pointer::{Axis, COLUMN_PX, Shape};
use crate::raster::Rect;
use crate::selection::Mods;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Press(i32, i32),
    Motion(i32, i32),
    Release(i32, i32),
    /// The wheel at (`x`, `y`), turned `rows` rows (positive is down).
    Scroll(i32, i32, i32),
    /// The wheel tilted at (`x`, `y`), or turned with Shift, by columns (positive is right).
    ScrollAcross(i32, i32, i32),
    /// Sent while `thumb` says that an arrow is held.
    Tick(Instant),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    /// The selection, a held box or the scroll moved.
    Moved,
    Toggled(usize),
    Same,
}

/// Px one arrow press scrolls sideways.
pub const NUDGE: i32 = 16;

fn moved(changed: bool) -> Took {
    if changed { Took::Moved } else { Took::Same }
}

impl<R: Rows> ListView<R> {
    /// None when the list does not take the event. A held box, thumb or divider follows the motion
    /// until the release; `checks` lets a press hold a check box.
    pub fn pointer(&mut self, ev: Input, lay: &Layout, rect: Rect, checks: bool) -> Option<Took> {
        match ev {
            Input::Press(x, y) if rect.contains(x, y) => {
                let hit = self.hit(lay, x, y);
                if checks {
                    self.press_check(hit);
                }
                self.thumb = ThumbDrag::default();
                self.bars.press_bar(hit.bar());
                self.resizing = None;
                match hit {
                    Hit::Check(i) | Hit::Row(i) => self.select(Some(i), lay),
                    Hit::Divider(i) => {
                        self.resizing = self.columns.get(i).map(|c| (i, x, c.width, c.own));
                    }
                    Hit::VBar(b) => {
                        let by = self.thumb.press(Axis::Vertical, b);
                        self.bar_by(Axis::Vertical, by, lay);
                    }
                    Hit::HBar(b) => {
                        let by = self.thumb.press(Axis::Horizontal, b);
                        self.bar_by(Axis::Horizontal, by, lay);
                    }
                    _ => {}
                }
                Some(Took::Moved)
            }
            Input::Motion(x, y) if self.held_check.holding() => {
                let hit = self.hit(lay, x, y);
                Some(moved(self.motion_check(hit)))
            }
            Input::Motion(x, y) => {
                if self.thumb.ticking() {
                    self.bars.motion(self.hit(lay, x, y).bar());
                }
                if let Some((i, from, width, _)) = self.resizing {
                    let before = self.columns.get(i).map(|c| c.width);
                    let u = lay.text;
                    self.resize_column(i, u.within(u.len(width) + x - from));
                    return Some(moved(self.columns.get(i).map(|c| c.width) != before));
                }
                if let Some(grab) = self.thumb.grab(Axis::Horizontal) {
                    let from = self.left_in(lay);
                    self.left = self.left_at(lay, x, grab);
                    return Some(moved(self.columns_moved(from)));
                }
                let grab = self.thumb.grab(Axis::Vertical)?;
                let top = self.top_at(lay, y, grab);
                let changed = top != self.top_in(lay);
                self.top = top;
                if changed {
                    self.rows_moved();
                }
                Some(moved(changed))
            }
            Input::Release(x, y) if self.held_check.holding() => {
                let hit = self.hit(lay, x, y);
                Some(match self.release_check(hit) {
                    Some(i) => Took::Toggled(i),
                    None => Took::Moved,
                })
            }
            Input::Release(..) if self.thumb.release() => Some(Took::Same),
            Input::Release(..) if self.resizing.take().is_some() => Some(Took::Same),
            Input::Scroll(x, y, rows) if rect.contains(x, y) => {
                Some(moved(self.scroll(rows as i64, lay)))
            }
            Input::ScrollAcross(x, y, cols) if rect.contains(x, y) => {
                Some(moved(self.hscroll(cols.saturating_mul(COLUMN_PX), lay)))
            }
            Input::Tick(now) => {
                let (axis, hit) = self.thumb.tick(now, self.bars.lit())?;
                Some(moved(self.bar_by(axis, Press::of(hit), lay)))
            }
            _ => None,
        }
    }

    fn bar_by(&mut self, axis: Axis, by: Press, lay: &Layout) -> bool {
        match axis {
            Axis::Vertical => self.scroll(by.by(1, lay.rows as i64), lay),
            Axis::Horizontal => {
                self.hscroll(by.by(NUDGE.into(), lay.body.width.into()) as i32, lay)
            }
        }
    }

    /// The column arrow over a divider and through its drag.
    pub fn shape(&self, lay: &Layout, x: i32, y: i32) -> Shape {
        match self.resizing {
            Some(_) => Shape::ColResize,
            None => self.hit(lay, x, y).shape(),
        }
    }

    /// Gives the column back the width it had at the press. True when a divider was held.
    pub fn cancel_resize(&mut self) -> bool {
        let Some((i, _, width, own)) = self.resizing.take() else {
            return false;
        };
        if let Some(col) = self.columns.get_mut(i) {
            (col.width, col.own) = (width, own);
        }
        true
    }

    /// Lets go of all the pointer holds, for a host whose window will not see the release.
    pub fn cancel_pointer(&mut self) {
        self.held_check.clear();
        self.resizing = None;
        self.moving = None;
        self.thumb = ThumbDrag::default();
        self.header.clear();
        self.bars.clear();
    }

    /// None when the list does not take the key. Space flips the focused row's check when
    /// `checks` may, else goes on with the name typed.
    pub fn key(&mut self, key: &form::Key, lay: &Layout, checks: bool) -> Option<Took> {
        if *key == form::Key::Escape && self.cancel_resize() {
            return Some(Took::Moved);
        }
        let flat = match key {
            form::Key::Edit(e) => form::flat_key(e)?,
            other => other.clone(),
        };
        let n = self.rows.len() as i64;
        let page = lay.rows as i64;
        let mods = Mods::default();
        let changed = match flat {
            form::Key::Up => self.step(-1, lay, mods),
            form::Key::Down => self.step(1, lay, mods),
            form::Key::Home => self.step(-n, lay, mods),
            form::Key::End => self.step(n, lay, mods),
            form::Key::PageUp => self.step(-page, lay, mods),
            form::Key::PageDown => self.step(page, lay, mods),
            form::Key::Left if lay.hscroll.is_some() => self.hscroll(-NUDGE, lay),
            form::Key::Right if lay.hscroll.is_some() => self.hscroll(NUDGE, lay),
            form::Key::Char(c) if self.typed.takes(c) => self.jump(c, lay),
            form::Key::Space if checks => {
                let i = self.selection.focus?;
                return Some(if self.toggle(i) {
                    self.selection.placed = false;
                    Took::Toggled(i)
                } else {
                    Took::Same
                });
            }
            form::Key::Space if self.typed.takes(' ') => self.jump(' ', lay),
            _ => return None,
        };
        Some(moved(changed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::widgets::scrollbar_parts;
    use crate::controls::listview::{Column, Row, layout};
    use crate::controls::metrics::ControlMetrics;
    use crate::controls::scrollbar::REPEAT_AFTER;

    const R: Rect = Rect::new(0, 0, 200, 100);

    fn checked(n: usize) -> ListView {
        ListView {
            columns: vec![Column::new("Name", 120), Column::new("Size", 60)],
            rows: (0..n)
                .map(|i| Row::new(None, vec![format!("file{i}.txt"), format!("{i} KB")]))
                .collect(),
            checks: Some(vec![true; n]),
            ..Default::default()
        }
    }

    #[test]
    fn a_space_goes_on_with_the_name_typed_on_a_list_without_checks() {
        let mut lv = checked(3);
        for (row, name) in ["blue", "blue hills", "blue lake"].into_iter().enumerate() {
            lv.rows[row].cells[0] = name.into();
        }
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let typed = |lv: &mut ListView, checks| {
            lv.select(Some(0), &lay);
            lv.typed = Default::default();
            for c in "blue".chars() {
                lv.key(&form::Key::Char(c), &lay, checks);
            }
            let took = lv.key(&form::Key::Space, &lay, checks);
            lv.key(&form::Key::Char('l'), &lay, checks);
            (took, lv.selection.focus)
        };
        assert_eq!(typed(&mut lv, true).0, Some(Took::Toggled(1)));
        lv.checks = None;
        assert_eq!(typed(&mut lv, false), (Some(Took::Same), Some(2)));
        lv.typed = Default::default();
        assert_eq!(lv.key(&form::Key::Space, &lay, false), None);
    }

    #[test]
    fn letters_jump_by_the_first_cell_and_scroll_the_row_in() {
        let mut lv = checked(40);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        lv.select(Some(30), &lay);
        for c in "file3".chars() {
            lv.key(&form::Key::Char(c), &lay, true);
        }
        assert_eq!(lv.selection.focus, Some(31));
        lv.key(&form::Key::Char('.'), &lay, true);
        assert_eq!(lv.selection.focus, Some(3), "\"file3.\" wraps to file3.txt");
        lv.typed = Default::default();
        for c in "file3".chars() {
            lv.key(&form::Key::Char(c), &lay, true);
        }
        let took = lv.key(&form::Key::Char('5'), &lay, true);
        assert_eq!((took, lv.selection.focus), (Some(Took::Moved), Some(35)), "\"file35\"");
        assert!(lv.top > 0, "scrolled to it");
        assert!(lv.checks.as_ref().unwrap()[35], "a letter flips no check");
    }

    #[test]
    fn the_thumb_drags_the_rows_until_the_release_and_the_track_pages() {
        let mut lv = checked(40);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let sb = lay.scrollbar.expect("a vertical bar");
        let p = scrollbar_parts(sb, 1, lv.top, lay.rows, lv.slots(), false, lay.thumb_min);
        let thumb = p.thumb.expect("a thumb");
        let (x, y) = (thumb.x + 2, thumb.y + 3);
        assert_eq!(lv.pointer(Input::Press(x, y), &lay, R, true), Some(Took::Moved));
        assert_eq!(
            lv.pointer(Input::Motion(x + 40, sb.bottom()), &lay, R, true),
            Some(Took::Moved),
            "off the bar's side it still steers"
        );
        let end = lv.max_top(&lay);
        assert_eq!(lv.top, end);
        assert_eq!(lv.pointer(Input::Release(x, sb.bottom()), &lay, R, true), Some(Took::Same));
        assert_eq!(lv.pointer(Input::Motion(x, sb.y), &lay, R, true), None, "let go");
        assert_eq!(lv.top, end);
        let back = sb.y + ControlMetrics::CLASSIC.scroll + 2;
        lv.pointer(Input::Press(x, back), &lay, R, true);
        assert_eq!(lv.top, end - lay.rows, "the track pages back");
        assert_eq!(
            lv.pointer(Input::Motion(x, sb.bottom()), &lay, R, true),
            None,
            "a page press holds no thumb"
        );
    }

    #[test]
    fn a_cancelled_pointer_lets_go_of_the_thumb_and_the_held_box() {
        let mut lv = checked(40);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let sb = lay.scrollbar.expect("a vertical bar");
        let p = scrollbar_parts(sb, 1, lv.top, lay.rows, lv.slots(), false, lay.thumb_min);
        let thumb = p.thumb.expect("a thumb");
        lv.pointer(Input::Press(thumb.x + 2, thumb.y + 3), &lay, R, true);
        lv.cancel_pointer();
        assert_eq!(lv.pointer(Input::Motion(thumb.x + 2, sb.bottom()), &lay, R, true), None);
        assert_eq!(lv.top, 0, "the rows stay put");

        let b = lv.check_rect(&lay, 1);
        lv.pointer(Input::Press(b.x + 2, b.y + 2), &lay, R, true);
        lv.cancel_pointer();
        assert!(!lv.held_check.holding());
        assert_eq!(lv.pointer(Input::Release(b.x + 2, b.y + 2), &lay, R, true), None);
        assert_eq!(lv.checks.as_ref().map(|c| c[1]), Some(true), "the box keeps its tick");
    }

    #[test]
    fn esc_mid_divider_drag_puts_the_width_back_and_ends_the_drag() {
        let mut lv = checked(3);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let edge = lay.header.x + lay.col_w(&lv.columns[0]);
        let y = lay.header.y + lay.header.height / 2;
        assert_eq!(lv.key(&form::Key::Escape, &lay, true), None, "no drag");
        lv.pointer(Input::Press(edge, y), &lay, R, true);
        lv.pointer(Input::Motion(edge + 30, y), &lay, R, true);
        assert_eq!(lv.columns[0].width, 150);
        assert_eq!(lv.key(&form::Key::Escape, &lay, true), Some(Took::Moved));
        assert_eq!(lv.columns[0].width, 120, "the width from the press");
        assert_eq!(
            lv.pointer(Input::Motion(edge + 20, y), &lay, R, true),
            None,
            "the drag is over"
        );
        assert_eq!(lv.columns[0].width, 120);
        assert_eq!(lv.shape(&lay, edge + 20, y), Shape::Default);
    }

    #[test]
    fn the_horizontal_arrows_nudge_the_columns_and_its_thumb_drags_them() {
        let mut lv = checked(3);
        lv.columns[0].width = 400;
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let hb = lay.hscroll.expect("the columns overflow the body");
        let forward = (hb.right() - 3, hb.y + 3);
        lv.pointer(Input::Press(forward.0, forward.1), &lay, R, true);
        assert_eq!(lv.left, NUDGE);
        let t0 = Instant::now();
        let tick = |lv: &mut ListView, at| lv.pointer(Input::Tick(at), &lay, R, true);
        assert_eq!(tick(&mut lv, t0), None, "the first tick sets the pause");
        assert_eq!(tick(&mut lv, t0 + REPEAT_AFTER), Some(Took::Moved));
        assert_eq!(lv.left, 2 * NUDGE);
        lv.pointer(Input::Motion(5, 5), &lay, R, true);
        assert_eq!(tick(&mut lv, t0 + 2 * REPEAT_AFTER), None, "off the arrow");
        lv.pointer(Input::Release(5, 5), &lay, R, true);
        lv.left = NUDGE;
        let (visible, total) = (lay.body.width as usize, lay.total_w as usize);
        let p = scrollbar_parts(hb, 1, NUDGE as usize, visible, total, true, lay.thumb_min);
        let thumb = p.thumb.expect("a thumb");
        let (x, y) = (thumb.x + 2, hb.y + 3);
        lv.pointer(Input::Press(x, y), &lay, R, true);
        assert_eq!(
            lv.pointer(Input::Motion(hb.right(), y - 30), &lay, R, true),
            Some(Took::Moved),
            "off the bar's side it still steers"
        );
        assert_eq!(lv.left, lay.total_w - lay.body.width);
        assert_eq!(lv.top, 0, "a horizontal drag leaves the rows");
        assert_eq!(lv.pointer(Input::Release(x, y), &lay, R, true), Some(Took::Same));
        let back = hb.x + ControlMetrics::CLASSIC.scroll + 2;
        lv.pointer(Input::Press(back, y), &lay, R, true);
        assert_eq!(lv.left, lay.total_w - 2 * lay.body.width, "the track pages back");
    }

    #[test]
    fn left_and_right_scroll_columns_wider_than_the_list_and_pick_nothing() {
        let mut lv = checked(3);
        let key = |lv: &mut ListView, key| {
            let lay = layout(lv, R, &ControlMetrics::CLASSIC);
            (lv.key(&key, &lay, true), lv.left)
        };
        assert_eq!(key(&mut lv, form::Key::Right), (None, 0), "every column shows");
        lv.columns[0].width = 400;
        lv.selection.set_only(Some(1));
        let picked = lv.selection.clone();
        assert_eq!(key(&mut lv, form::Key::Right), (Some(Took::Moved), NUDGE));
        assert_eq!(key(&mut lv, form::Key::Left), (Some(Took::Moved), 0));
        assert_eq!(key(&mut lv, form::Key::Left), (Some(Took::Same), 0));
        assert_eq!(lv.selection, picked);
    }

    #[test]
    fn a_list_entered_with_nothing_focused_keys_from_its_first_row_unselected() {
        let mut lv = checked(3);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        lv.selection.enter(lv.rows.len());
        assert_eq!((lv.selection.focus, lv.selection.picked()), (Some(0), None));
        assert_eq!(lv.key(&form::Key::Space, &lay, true), Some(Took::Toggled(0)));
        assert_eq!(lv.key(&form::Key::Down, &lay, false), Some(Took::Moved));
        assert_eq!(lv.selection.picked(), Some(1), "Down leaves the first row");
        let mut lv = checked(3);
        lv.selection.enter(lv.rows.len());
        assert_eq!(lv.key(&form::Key::Down, &lay, false), Some(Took::Moved));
        assert_eq!(lv.selection.picked(), Some(0), "Down picks the first row");
        lv.key(&form::Key::Down, &lay, false);
        assert_eq!(lv.selection.picked(), Some(1), "the next Down moves on");
        let mut lv = checked(3);
        lv.selection.focus = Some(1);
        lv.key(&form::Key::Down, &lay, false);
        assert_eq!(
            lv.selection.picked(),
            Some(2),
            "Down moves on from a focus the list did not place"
        );
        let mut lv = checked(3);
        lv.selection.enter(lv.rows.len());
        lv.key(&form::Key::Up, &lay, false);
        assert_eq!(lv.selection.picked(), Some(0), "Up stays on the first row");
        let mut lv = checked(3);
        lv.selection.enter(lv.rows.len());
        lv.key(&form::Key::Char('f'), &lay, false);
        assert_eq!(lv.selection.picked(), Some(0), "a letter finds the first row");
    }

    #[test]
    fn a_box_flips_on_a_release_over_it_and_space_flips_the_focused_row() {
        let mut lv = checked(3);
        let lay = layout(&lv, R, &ControlMetrics::CLASSIC);
        let b = lv.check_rect(&lay, 1);
        let (x, y) = (b.x + 2, b.y + 2);
        assert_eq!(lv.pointer(Input::Press(x, y), &lay, R, true), Some(Took::Moved));
        assert_eq!(lv.selection.focus, Some(1));
        assert_eq!(lv.pointer(Input::Release(x, y), &lay, R, true), Some(Took::Toggled(1)));
        assert_eq!(lv.checks.as_deref(), Some(&[true, false, true][..]));
        assert_eq!(lv.key(&form::Key::Space, &lay, true), Some(Took::Toggled(1)));
        assert_eq!(lv.key(&form::Key::Space, &lay, false), None);
        assert_eq!(lv.key(&form::Key::Down, &lay, false), Some(Took::Moved));
        lv.pointer(Input::Press(x, y), &lay, R, false);
        assert_eq!(
            lv.pointer(Input::Release(x, y), &lay, R, false),
            None,
            "no box is held while checks may not flip"
        );
        assert_eq!(lv.pointer(Input::Press(R.right() + 5, 5), &lay, R, true), None);
    }
}
