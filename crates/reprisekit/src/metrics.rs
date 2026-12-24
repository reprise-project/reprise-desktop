//! The sizes a look lays its common controls out with. Layout and paint read the same values, so a
//! control's hit area and its drawing agree.

use crate::raster::Insets;

/// In logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlMetrics {
    /// The circle's side.
    pub radio: i32,
    /// From the item's left edge to the circle's; a pixel right of a check box's.
    pub radio_x: i32,
    /// From the item's left edge to the label's.
    pub radio_label: i32,
    /// The box's side.
    pub check: i32,
    /// From the box's left edge to the label's.
    pub check_label: i32,
    /// From the box's left edge to a label's second line.
    pub check_wrap: i32,
    /// How far below a one-line label's row both lines of a two-line label sit.
    pub check_wrap_dy: i32,
    /// A scrollbar's thickness and its arrow buttons' side.
    pub scroll: i32,
    pub thumb_min: i32,
    /// Width, inside the field's frame.
    pub combo_drop: i32,
    /// Between a focused combo's highlight and its drop button.
    pub combo_gap: i32,
    /// A row of an open list without icons; a shell list's rows are 16 px in every look.
    pub combo_row: i32,
    pub list_row: i32,
    /// Button column width of the year and time fields.
    pub buddy_spin: i32,
    /// Whether those buttons sit inside the field's frame rather than beside it.
    pub buddy_spin_inside: bool,
    /// Width; the trackbar is 10 px wider, for its ticks and a gap either side.
    pub vtrack_thumb: i32,
    pub list_header: i32,
    /// How far short of a right-aligned sorted column's end its arrow stops.
    pub header_arrow_end: i32,
    /// Whether the arrow is centred over the header's top rows, the title keeping its place, rather
    /// than after the title.
    pub header_arrow_over: bool,
    /// Whether a selected list or tree row is a box across the row, clickable anywhere, rather than
    /// a highlight on its label.
    pub item_box: bool,
    pub status_bar: i32,
    /// Round a flyout's contents ([`crate::flyout`]).
    pub flyout_border: i32,
    /// Side of the analog clock beside the popup's calendar; 0 for none.
    pub clock_face: i32,
    pub task: TaskMetrics,
    pub bar: BarMetrics,
    pub rebar: RebarMetrics,
    /// The big labelled strip.
    pub toolbar: ToolbarMetrics,
    pub menubar: MenuBarMetrics,
    pub address: AddressMetrics,
    pub places: PlacesMetrics,
    pub file_dlg: FileDlgMetrics,
    pub start_menu: StartMenuMetrics,
    /// How rows that hold text grow with its size ([`ControlMetrics::grown`]).
    pub text: crate::theme::TextUnits,
}

/// Logical px in from the menu's edges, border included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartMenuMetrics {
    /// The menu's own rows; the band sits `root.left` in too.
    pub root: Insets,
    pub sub: Insets,
    /// From each end of its row to a separator's line.
    pub separator_x: i32,
    /// Menu bars and context menus ink a lit row's submenu arrow `hilight_text`; this keeps
    /// `menu_text`.
    pub lit_arrow_menu_text: bool,
}

impl StartMenuMetrics {
    pub const CLASSIC: StartMenuMetrics = StartMenuMetrics {
        root: Insets::new(3, 3, 3, 3),
        sub: Insets::new(3, 3, 3, 3),
        separator_x: 1,
        lit_arrow_menu_text: false,
    };
}

/// Logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacesMetrics {
    /// Height, and the pitch from one icon to the next.
    pub tile: i32,
    /// From the tile's top.
    pub icon_top: i32,
    pub icon: i32,
    /// From the icon's bottom to the label.
    pub label_gap: i32,
    /// Added to the text size between wrapped label lines.
    pub line_lead: i32,
}

impl PlacesMetrics {
    pub const CLASSIC: PlacesMetrics = PlacesMetrics {
        tile: 65,
        icon_top: 3,
        icon: 32,
        label_gap: 3,
        line_lead: 2,
    };

    /// The icon's top stays.
    fn grown(self, u: crate::theme::TextUnits) -> PlacesMetrics {
        PlacesMetrics {
            tile: self.icon_top + u.len(self.tile - self.icon_top),
            icon: u.len(self.icon),
            ..self
        }
    }

    /// Shrinks icons, and tiles with them, toward Classic's 32 px until `n` tiles fit in `height`
    /// px.
    pub fn fit(self, n: usize, height: i32) -> PlacesMetrics {
        let n = n as i32;
        let over = n * self.tile - height;
        if n == 0 || over <= 0 {
            return self;
        }
        let icon = (self.icon - (over + n - 1) / n).max(self.least_icon());
        PlacesMetrics {
            tile: self.tile - (self.icon - icon),
            icon,
            ..self
        }
    }

    fn least_icon(self) -> i32 {
        self.icon.min(PlacesMetrics::CLASSIC.icon)
    }
}

/// Logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileDlgMetrics {
    /// How far below Classic's place every row sits.
    pub dy: i32,
}

impl FileDlgMetrics {
    pub const CLASSIC: FileDlgMetrics = FileDlgMetrics { dy: 0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressMetrics {
    /// Width, from the field's end to the band's right stripe.
    pub go_w: i32,
    /// From each side of the button to its lit frame.
    pub go_frame_x: i32,
}

impl AddressMetrics {
    pub const CLASSIC: AddressMetrics = AddressMetrics {
        go_w: 57,
        go_frame_x: 0,
    };
}

/// Logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RebarMetrics {
    /// Rows of face above the rebar.
    pub top: i32,
    /// Whether the first band wears a line along its top; every band after it does.
    pub first_line: bool,
    /// The line under the last band that closes the rebar off.
    pub closing: i32,
    /// Rows between a band's line and its content; the band grows by as many.
    pub band_top: i32,
}

impl RebarMetrics {
    pub const CLASSIC: RebarMetrics = RebarMetrics {
        top: 1,
        first_line: true,
        closing: 2,
        band_top: 0,
    };
}

/// The big labelled strip, logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarMetrics {
    pub height: i32,
    /// The first item's left edge, from the strip's.
    pub lead: i32,
    /// Without a drop part (Search, Folders).
    pub labelled: ButtonPads,
    /// Icon only (Up).
    pub bare: ButtonPads,
    /// A labelled drop button's main part (Back).
    pub split: ButtonPads,
    /// A drop button's main part without a label (Forward).
    pub split_empty: ButtonPads,
    /// A labelled drop button's drop part, wide.
    pub split_drop: i32,
    /// A labelled drop button's arrow below the strip's middle; an unlabelled one's sits 1 px below
    /// in every look.
    pub split_arrow_dy: i32,
}

/// The icon box's inset, the gap from the box to the label, and the space after the label (or the
/// box, without a label).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonPads {
    pub inset: i32,
    pub gap: i32,
    pub trail: i32,
}

impl ToolbarMetrics {
    pub const CLASSIC: ToolbarMetrics = ToolbarMetrics {
        height: 30,
        lead: 1,
        labelled: ButtonPads {
            inset: 3,
            gap: 5,
            trail: 7,
        },
        bare: ButtonPads {
            inset: 3,
            gap: 0,
            trail: 3,
        },
        split: ButtonPads {
            inset: 3,
            gap: 5,
            trail: 7,
        },
        split_empty: ButtonPads {
            inset: 3,
            gap: 0,
            trail: 7,
        },
        split_drop: 12,
        split_arrow_dy: 1,
    };

    /// A label line at 100% text.
    pub const LINE: i32 = 13;

    /// The label line grows, the pads stay.
    fn grown(self, u: crate::theme::TextUnits) -> ToolbarMetrics {
        ToolbarMetrics {
            height: self.height + u.len(Self::LINE) - Self::LINE,
            ..self
        }
    }
}

/// Titles on a window's own bar and on one in a rebar band, logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuBarMetrics {
    pub plain: MenuTitles,
    pub banded: MenuTitles,
    /// Rows at the bottom of a window's own bar in the `window` colour.
    pub line: i32,
}

impl MenuBarMetrics {
    pub const CLASSIC: MenuBarMetrics = MenuBarMetrics {
        plain: MenuTitles::CLASSIC,
        banded: MenuTitles::CLASSIC,
        line: 0,
    };

    pub fn titles(&self, banded: bool) -> &MenuTitles {
        if banded { &self.banded } else { &self.plain }
    }
}

/// Title frames, logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuTitles {
    pub bar_h: i32,
    /// From the bar's left edge.
    pub first_x: i32,
    /// From the bar's top.
    pub frame_y: i32,
    pub frame_h: i32,
    /// Either side of the text in its frame.
    pub pad: i32,
    /// Below the frame's middle.
    pub text_dy: i32,
}

impl MenuTitles {
    /// The frames keep their place from the bar's top.
    fn taller(self, by: i32) -> MenuTitles {
        MenuTitles {
            bar_h: self.bar_h + by,
            frame_h: self.frame_h + by,
            ..self
        }
    }

    pub const CLASSIC: MenuTitles = MenuTitles {
        bar_h: 20,
        first_x: 2,
        frame_y: 1,
        frame_h: 18,
        pad: 7,
        text_dy: 0,
    };
}

/// Logical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskMetrics {
    /// Columns of window colour before the background starts.
    pub lead: i32,
    /// Above the first group's title band.
    pub top: i32,
    /// A group's title band.
    pub header: i32,
    /// A group's left edge, from the pane's.
    pub section_x: i32,
    /// Pane width less group width.
    pub section_inset: i32,
    /// How far right of Classic's place a body's text sits.
    pub text_dx: i32,
    /// Rows of window colour under the background.
    pub foot: i32,
    /// A line of a link's or a Details line's text.
    pub line: i32,
}

impl TaskMetrics {
    pub const CLASSIC: TaskMetrics = TaskMetrics {
        lead: 0,
        top: 13,
        header: 23,
        section_x: 12,
        section_inset: 14,
        text_dx: 0,
        foot: 0,
        line: 13,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarMetrics {
    /// Round the whole bar, each side.
    pub ring: i32,
    /// The title strip, inside the ring.
    pub header: i32,
    /// Under the strip.
    pub line: i32,
    /// The title's left edge in the strip, and how far below the strip's middle its line sits.
    pub title_x: i32,
    pub title_dy: i32,
    /// The close box's left edge counts from the strip's right edge.
    pub close_w: i32,
    pub close_h: i32,
    pub close_right: i32,
    pub close_top: i32,
}

impl BarMetrics {
    pub const CLASSIC: BarMetrics = BarMetrics {
        ring: 2,
        header: 20,
        line: 2,
        title_x: 8,
        title_dy: 0,
        close_w: 16,
        close_h: 14,
        close_right: 21,
        close_top: 2,
    };
}

impl ControlMetrics {
    pub const CLASSIC: ControlMetrics = ControlMetrics {
        radio: 12,
        radio_x: 0,
        radio_label: 17,
        check: 13,
        check_label: 18,
        check_wrap: 19,
        check_wrap_dy: 0,
        scroll: 16,
        thumb_min: 8,
        combo_drop: 16,
        combo_gap: 0,
        combo_row: 13,
        list_row: 17,
        buddy_spin: 16,
        buddy_spin_inside: false,
        vtrack_thumb: 21,
        list_header: 17,
        header_arrow_end: 7,
        header_arrow_over: false,
        item_box: false,
        status_bar: 22,
        flyout_border: 2,
        clock_face: 0,
        task: TaskMetrics::CLASSIC,
        bar: BarMetrics::CLASSIC,
        rebar: RebarMetrics::CLASSIC,
        toolbar: ToolbarMetrics::CLASSIC,
        menubar: MenuBarMetrics::CLASSIC,
        address: AddressMetrics::CLASSIC,
        places: PlacesMetrics::CLASSIC,
        file_dlg: FileDlgMetrics::CLASSIC,
        start_menu: StartMenuMetrics::CLASSIC,
        text: crate::theme::TextUnits::ONE,
    };
}

impl ControlMetrics {
    /// For text grown by `u`: rows, check boxes and radio buttons grow with the text
    /// ([`TextUnits::len`](crate::theme::TextUnits::len)), scrollbars, drop buttons and spin
    /// columns by [`TextUnits::small`](crate::theme::TextUnits::small), icons not at all.
    /// `vtrack_thumb` stays: a trackbar's layout grows it ([`crate::trackbar::layout_grown`]).
    pub fn grown(self, u: crate::theme::TextUnits) -> ControlMetrics {
        let k = u.small();
        ControlMetrics {
            radio: u.len(self.radio),
            radio_x: u.len(self.radio_x),
            radio_label: u.len(self.radio_label),
            check: u.len(self.check),
            check_label: u.len(self.check_label),
            check_wrap: u.len(self.check_wrap),
            scroll: k * self.scroll,
            thumb_min: k * self.thumb_min,
            combo_drop: k * self.combo_drop,
            buddy_spin: k * self.buddy_spin,
            combo_row: u.len(self.combo_row),
            list_row: u.len(self.list_row),
            list_header: u.len(self.list_header),
            menubar: MenuBarMetrics {
                plain: self
                    .menubar
                    .plain
                    .taller(u.len(self.menubar.plain.bar_h) - self.menubar.plain.bar_h),
                banded: self
                    .menubar
                    .banded
                    .taller(u.len(self.menubar.banded.bar_h) - self.menubar.banded.bar_h),
                ..self.menubar
            },
            places: self.places.grown(u),
            toolbar: self.toolbar.grown(u),
            status_bar: u.len(self.status_bar),
            task: TaskMetrics {
                header: u.len(self.task.header),
                line: u.len(self.task.line),
                ..self.task
            },
            bar: BarMetrics {
                header: u.len(self.bar.header),
                close_w: u.len(self.bar.close_w),
                close_h: u.len(self.bar.close_h),
                close_right: u.len(self.bar.close_right),
                close_top: u.len(self.bar.close_top),
                ..self.bar
            },
            text: u,
            ..self
        }
    }
}

impl ControlMetrics {
    /// At 100% text: what a layout in 100% px reserves before it grows through
    /// [`ControlMetrics::text`].
    pub fn check_100(&self) -> i32 {
        self.text.within(self.check)
    }

    /// Px a check box or radio button of `side` px grew from 100% text.
    pub fn glyph_growth(&self, side: i32) -> i32 {
        side - self.text.within(side)
    }

    /// Px a scrollbar grew from 100% text.
    pub fn scroll_growth(&self) -> i32 {
        self.scroll - self.scroll / self.text.small()
    }
}

impl Default for ControlMetrics {
    fn default() -> ControlMetrics {
        ControlMetrics::CLASSIC
    }
}
