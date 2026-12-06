//! Image > Resize: a size and a filter for the picture shown, then Save As writes it resized,
//! as a new file or over the shown one.

use super::*;
use crate::save::Shown;
use repriseapp::decode::mem_total;
use repriseapp::picture::{Filter, resize_bytes, work_cap};
use repriseapp::resizeform::{self, MAX_SIDE};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};

pub(crate) const RESIZE: WinId = WinId::named("resize");

const OK: &str = "ok";
const CANCEL: &str = "cancel";

pub(crate) const CLIENT: (i32, i32) = (
    resizeform::GROUP.x * 2 + resizeform::GROUP.width,
    resizeform::GROUP.y + resizeform::GROUP.height + 8 + BUTTON_H + 8,
);

/// The size and filter Save As writes the picture at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Resize {
    pub(crate) size: (u32, u32),
    pub(crate) filter: Filter,
}

/// The dialog: the Resize group with OK and Cancel along the bottom.
pub(crate) fn form() -> Form {
    let (w, h) = CLIENT;
    let mut items = resizeform::items();
    let y = h - BUTTON_H - 8;
    items.push(Item::button(
        OK,
        Rect::new(w - 2 * BUTTON_W - 14, y, BUTTON_W, BUTTON_H),
        &reprisekit::kit_tr!("ok"),
        true,
        true,
    ));
    items.push(Item::button(
        CANCEL,
        Rect::new(w - BUTTON_W - 8, y, BUTTON_W, BUTTON_H),
        &reprisekit::kit_tr!("cancel"),
        true,
        false,
    ));
    Form::new(items)
}

/// Resize's fields and the picture they were opened on, which OK resizes.
pub(crate) struct Dialog {
    pub(crate) form: Form,
    from: Shown,
}

fn px((w, h): (u32, u32)) -> u64 {
    u64::from(w) * u64::from(h)
}

/// The most memory a save of a `from` picture resized to `to` holds at once: the picture it
/// reads, beside the most of its turned copy and RGBA, that RGBA and the resize's work, or the
/// resized picture with its encoder's RGB copy and file.
fn save_bytes(from: (u32, u32), to: (u32, u32), filter: Filter) -> u64 {
    let turning = 8 * px(from);
    let resizing = 4 * px(from) + resize_bytes(from, to, filter);
    let encoding = 11 * px(to);
    4 * px(from) + turning.max(resizing).max(encoding)
}

/// `r` for a `from` picture, refused when its save needs more than `cap` bytes or a side past
/// [`MAX_SIDE`]; the text says whether Nearest Neighbor would fit.
fn within(from: (u32, u32), r: Resize, cap: u64) -> Result<Resize, String> {
    let fits = |filter| save_bytes(from, r.size, filter) <= cap;
    let sides = r.size.0 <= MAX_SIDE as u32 && r.size.1 <= MAX_SIDE as u32;
    match (sides && fits(r.filter), sides && fits(Filter::Nearest)) {
        (true, _) => Ok(r),
        (false, true) => Err(tr!("resize-too-large", fix = "filter")),
        (false, false) => Err(tr!("resize-too-large", fix = "size")),
    }
}

impl Resize {
    /// This resize, asked of an `old` picture, for the `new` one its file now holds: each side
    /// scaled as that side changed.
    pub(crate) fn rescaled(self, old: (u32, u32), new: (u32, u32)) -> Result<Resize, String> {
        if old == new {
            return Ok(self);
        }
        let side = |s: u32, n: u32, o: u32| {
            let o = u64::from(o.max(1));
            ((u64::from(s) * u64::from(n) + o / 2) / o).clamp(1, u32::MAX.into()) as u32
        };
        let size = (
            side(self.size.0, new.0, old.0),
            side(self.size.1, new.1, old.1),
        );
        // The save also holds the old picture, which the shown frame keeps.
        let cap = work_cap(mem_total()).saturating_sub(4 * px(old));
        within(new, Resize { size, ..self }, cap)
    }
}

impl Viewer {
    pub(crate) fn resize_dialog(&mut self) {
        if let Some(from) = self.shown() {
            self.resize = Some(Dialog { form: form(), from });
        }
    }

    /// Closes Resize and any error box over it.
    fn close_resize(&mut self) {
        self.resize = None;
        self.error.withdraw(|w| w == RESIZE);
    }

    pub(crate) fn resize_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::CloseRequest {
            self.close_resize();
            return Reply::redraw_all();
        }
        let Some(d) = self.resize.as_mut() else {
            return Reply::none();
        };
        let (w, h) = d.from.faced_size();
        let base = (w as i32, h as i32);
        match repriseapp::keys::form_input(&mut d.form, &ev, ctx) {
            Some(form::Event::Cancel | form::Event::Pressed(CANCEL)) => {
                self.close_resize();
                Reply::redraw_all()
            }
            Some(form::Event::Default | form::Event::Pressed(OK)) => {
                match resize_of(&d.form, base, work_cap(mem_total())) {
                    Ok(r) => {
                        let from = self.resize.take().map(|d| d.from);
                        self.close_resize();
                        if let Some(from) = from {
                            self.saveas_of(from.resized(r));
                        }
                    }
                    Err(text) => self.fail_over(RESIZE, &text),
                }
                Reply::redraw_all()
            }
            Some(form::Event::Changed(id)) => {
                resizeform::follow(&mut d.form, id, base, MAX_SIDE);
                Reply::redraw()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }
}

/// What the fields ask of a `base` picture, refused past `cap` bytes of memory.
fn resize_of(f: &Form, base: (i32, i32), cap: u64) -> Result<Resize, String> {
    let (w, h) = resizeform::size(f, base, MAX_SIDE)?;
    let r = Resize {
        size: (w as u32, h as u32),
        filter: resizeform::filter(f),
    };
    within((base.0 as u32, base.1 as u32), r, cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(pct: &str, filter: Filter) -> Form {
        let mut f = form();
        f.show_edit_text(resizeform::H, pct);
        f.show_edit_text(resizeform::V, pct);
        let at = Filter::ALL.iter().position(|&x| x == filter).unwrap();
        f.set_combo(resizeform::FILTER, at);
        f
    }

    #[test]
    fn a_24_megapixel_photo_halves_with_lanczos_within_a_2_gb_machine() {
        let f = asking("50", Filter::Lanczos3);
        let asked = Ok(Resize {
            size: (3000, 2000),
            filter: Filter::Lanczos3,
        });
        assert_eq!(
            resize_of(&f, (6000, 4000), work_cap(Some(2_000_000_000))),
            asked
        );
        assert_eq!(resize_of(&f, (6000, 4000), work_cap(None)), asked);
    }

    #[test]
    fn a_resize_past_the_memory_cap_says_whether_another_filter_fits() {
        let f = asking("200", Filter::Bicubic);
        let cap = save_bytes((100, 50), (200, 100), Filter::Bicubic);
        let asked = Resize {
            size: (200, 100),
            filter: Filter::Bicubic,
        };
        assert_eq!(resize_of(&f, (100, 50), cap), Ok(asked));
        assert_eq!(
            resize_of(&f, (100, 50), cap - 1),
            Err("The picture is too large to resize with this filter.".into())
        );
        let nearest = save_bytes((100, 50), (200, 100), Filter::Nearest);
        assert_eq!(
            resize_of(&f, (100, 50), nearest - 1),
            Err("The picture is too large to resize to this size.".into())
        );
    }

    #[test]
    fn a_file_that_changed_shape_is_resized_by_the_same_factors() {
        let r = Resize {
            size: (3, 4),
            filter: Filter::Bilinear,
        };
        assert_eq!(r.rescaled((6, 2), (6, 2)), Ok(r));
        assert_eq!(
            r.rescaled((6, 2), (12, 1)),
            Ok(Resize {
                size: (6, 2),
                filter: Filter::Bilinear
            })
        );
    }
}
