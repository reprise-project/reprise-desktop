//! The shell's chrome, under a look whose frame's glass runs down under the client
//! ([`crate::look::client_glass`]): the nav row over the glass (Back and Forward with the recent
//! places, the crumbs, the search field), the command bar (Organize, New folder, Views, the help
//! mark), the navigation pane of places beside the view, and the dialog band under them holding
//! File name, the type filter, the host's extra rows and the buttons. Other looks keep Look in,
//! the toolbar and the places bar.
//!
//! The crumbs are the folder's Look in chain down to it; each carries its folder's id. A chevron
//! after the last crumb lists the folders the view holds; any other asks the host
//! ([`Event::NeedChevron`]), and its menu shows "(Empty)" until [`FileDlg::set_chevron`] answers
//! for the folder it asked about while that menu is still open. The search narrows the listing
//! to the names holding what is typed, with no listing of its own; Enter in it searches below the
//! folder ([`super::found`]).
//!
//! The navigation pane holds a Favorites heading over the places but Computer and the pinned
//! folders, then Computer over its drives ([`FileDlg::set_drives`]). Its width is fixed.

use super::context::{Cmd, Row};
use super::{
    BUTTON_W, Bar, Crumb, DlgMode, Event, FIELD_X, FILENAME_H, FILETYPE_H, FileDlg, Focus,
    FolderId, Hit, LABEL_DY, Layout as DlgLayout, Pending, ROW_LABEL_X, SHELL_LEAST, cancel_label,
    filename_label, split_mnemonic, views_items,
};
use crate::art::cmdglyph::{self, CmdGlyph};
use crate::classic::widgets::{BUTTON_H, FIELD_PAD};
use crate::controls::breadcrumb::{self, Part};
use crate::controls::combo;
use crate::controls::commandbar::{self, Commandbar, RightItem};
use crate::controls::explorerbar::{self, ExplorerBar, NAV_DIVIDER_W};
use crate::controls::form;
use crate::controls::hosted::Hosted;
use crate::controls::listview::NUDGE;
use crate::controls::menu::{ContextBitmaps, MenuItem, MenuStyle};
use crate::controls::metrics::ControlMetrics;
use crate::controls::navrow::{self, NavRow};
use crate::controls::shellview::{self, Mode};
use crate::controls::treeview::{self, Node, Style, TreeView};
use crate::glob;
use crate::look::Paint;
use crate::look::widgets::item;
use crate::pointer::{Axis, Click};
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::textedit::{Caret, EditKey};
use crate::theme::{Theme, line_growth};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The client the dialog opens at under the shell chrome, at 100% text: as wide as the
/// navigation pane and a Details view of four columns need, as tall as that width keeps the
/// dialog's 1.86 to 1.
pub const SHELL_CLIENT: (i32, i32) = (780, 420);
/// The narrowest client under the chrome at 100% text, unless the nav row needs more.
const SHELL_MIN_W: i32 = 420;
/// The navigation pane's width at 100% text; its divider follows it.
const PANE_W: i32 = 158;
/// The band's rows: in from the client's sides, down from the band's top to File name, File
/// name's field from the label's left edge, between the rows, and under the buttons.
const FOOT_X: i32 = 12;
const FOOT_TOP: i32 = 10;
const FOOT_FIELD_X: i32 = FOOT_X + FIELD_X - ROW_LABEL_X;
const FOOT_GAP: i32 = 8;
const FOOT_BOTTOM: i32 = 10;
/// The type filter's width, right of File name, and the room between them.
const TYPE_W: i32 = 180;
const TYPE_GAP: i32 = 10;
/// The room between the accept button and Cancel.
const BUTTON_GAP: i32 = 10;
/// The recent places menu's rows on either side of the folder shown.
const RECENT_ROWS: usize = 8;

/// The command bar's left commands.
const ORGANIZE: u32 = 0;
const NEW_FOLDER: u32 = 1;

/// The pane's node ids: a place's is its index, a drive's is its index past `DRIVE`, and the
/// Favorites heading's opens nothing.
const DRIVE: u64 = 1 << 32;
const HEADING: u64 = u64::MAX;

/// A drive the navigation pane lists under Computer.
#[derive(Clone, Debug, PartialEq)]
pub struct NavDrive {
    pub label: String,
    pub icon: Option<Canvas>,
    pub id: FolderId,
}

/// A menu the chrome opens: from Organize, Views, », the recent places, the chevron after
/// crumb `i`, or «.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Organize,
    Views,
    More,
    Recent,
    Chevron(usize),
    Folded,
}

/// The chrome's state; under a look without it the dialog keeps it but shows none of it.
#[derive(Clone, Debug)]
pub(super) struct Chrome {
    pub(super) nav: NavRow,
    pub(super) bar: Commandbar,
    pub(super) tree: TreeView,
    /// Organize > Layout > Navigation pane.
    pub(super) pane: bool,
    /// Each folder shown so far, by id: its name and icon, which the recent places wear.
    seen: HashMap<FolderId, (String, Option<Canvas>)>,
    /// The whole listing while a search narrows the view to `shell.entries`.
    pub(super) unsearched: Option<Vec<shellview::Entry>>,
    pub(super) found: super::found::Found,
    /// The subfolders the host listed for the chevron menu open now.
    pub(super) chevron: Option<(FolderId, Vec<(String, FolderId)>)>,
    drives: Vec<NavDrive>,
    /// The place Computer is, which the drives sit under.
    computer: Option<usize>,
    favorites_icon: Option<Canvas>,
    /// The places' icons in the pane, in the places' order.
    pane_icons: Vec<Option<Canvas>>,
    /// The address's text in edit mode: the folder's path.
    place_text: String,
    /// The crumbs' folders, in the crumbs' order.
    trail: Vec<FolderId>,
    /// A drag rests on the navigation pane.
    pub(super) pane_drop: bool,
    /// A drag of files rests on the file list.
    pub(super) list_drop: bool,
}

/// The address field has no equality: its icon and typed text stand in for it. Hot and pressed
/// parts are left out, as they follow the pointer.
impl PartialEq for Chrome {
    fn eq(&self, o: &Chrome) -> bool {
        let (a, b) = (&self.nav, &o.nav);
        let typed =
            |c: &breadcrumb::Breadcrumb| c.edit.combo.edit.as_ref().map(|e| e.text().to_string());
        a.buttons == b.buttons
            && a.search == b.search
            && a.crumbs.crumbs == b.crumbs.crumbs
            && a.crumbs.editing() == b.crumbs.editing()
            && a.crumbs.searching == b.crumbs.searching
            && a.crumbs.open_menu == b.crumbs.open_menu
            && a.crumbs.edit.combo.icon == b.crumbs.edit.combo.icon
            && typed(&a.crumbs) == typed(&b.crumbs)
            && self.bar == o.bar
            && self.tree == o.tree
            && self.pane == o.pane
            && self.seen == o.seen
            && self.unsearched == o.unsearched
            && self.found == o.found
            && self.chevron == o.chevron
            && self.drives == o.drives
            && self.computer == o.computer
            && self.favorites_icon == o.favorites_icon
            && self.pane_icons == o.pane_icons
            && self.place_text == o.place_text
            && self.trail == o.trail
            && self.pane_drop == o.pane_drop
    }
}

impl Chrome {
    pub(super) fn new() -> Chrome {
        Chrome {
            nav: NavRow::default(),
            bar: Commandbar {
                left: command_items(),
                right: vec![RightItem::Views, RightItem::Help],
                ..Commandbar::default()
            },
            tree: TreeView::new(Vec::new(), Style::Nav),
            pane: true,
            seen: HashMap::new(),
            unsearched: None,
            found: Default::default(),
            chevron: None,
            drives: Vec::new(),
            computer: None,
            favorites_icon: None,
            pane_icons: Vec::new(),
            place_text: String::new(),
            trail: Vec::new(),
            pane_drop: false,
            list_drop: false,
        }
    }
}

fn command_items() -> Vec<commandbar::Item> {
    vec![
        commandbar::Item::new(tr!("filedlg-organize"), ORGANIZE).drop(commandbar::Drop::Menu),
        commandbar::Item::new(tr!("filedlg-new-folder-command"), NEW_FOLDER),
    ]
}

/// Whether `look` takes the chrome: its frame's glass runs down under the client.
pub(super) fn takes_chrome(look: &crate::look::Look) -> bool {
    let part = crate::style::Part::MaxClientGlass;
    look.style().and_then(|s| s.part(part)).is_some()
}

/// The chrome's parts in a client, laid out without text: what the view, the keys and the
/// size limits need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub(super) nav: Rect,
    pub(super) bar: Rect,
    /// Between the command bar and the band.
    pub(super) content: Rect,
    /// The pane and its divider while it shows.
    pub(super) pane: Option<Rect>,
    /// The view's frame, grown by [`FIELD_PAD`] so its ring falls outside `content`.
    pub(super) view: Rect,
    pub(super) band_y: i32,
}

/// The chrome's parts laid out with text.
#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub(super) frame: Frame,
    pub(super) nav: navrow::Layout,
    pub(super) bar: commandbar::Layout,
    pub(super) pane: Option<explorerbar::Layout>,
    pub(super) tree: Option<treeview::Layout>,
}

/// The pane's divider bar, for [`explorerbar::nav_layout`].
fn pane_bar(width: i32) -> ExplorerBar {
    ExplorerBar {
        title: String::new(),
        width,
        hot_close: false,
        greyed: false,
    }
}

/// `crumbs`' chain down to row `at`: each row before it one level shallower than the last taken.
fn chain(crumbs: &[Crumb], at: usize) -> Vec<usize> {
    let Some(last) = crumbs.get(at) else {
        return Vec::new();
    };
    let mut out = vec![at];
    let mut depth = last.depth;
    for i in (0..at).rev() {
        if depth == 0 {
            break;
        }
        if crumbs[i].depth < depth {
            depth = crumbs[i].depth;
            out.push(i);
        }
    }
    out.reverse();
    out
}

/// What a pane row opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneRow {
    Heading,
    Place(usize),
    Drive(usize),
}

fn pane_row(id: u64) -> PaneRow {
    match id {
        HEADING => PaneRow::Heading,
        id if id >= DRIVE => PaneRow::Drive((id - DRIVE) as usize),
        id => PaneRow::Place(id as usize),
    }
}

/// The edit key a dialog key types into a field, as the rename box reads it.
pub(super) fn edit_key(key: form::Key) -> Option<EditKey> {
    Some(match key {
        form::Key::Edit(ek) => ek,
        form::Key::Backspace => EditKey::Backspace { word: false },
        form::Key::Space => EditKey::Insert(" ".into()),
        form::Key::Char(c) => EditKey::Insert(c.to_string()),
        form::Key::Left => EditKey::Left {
            select: false,
            word: false,
        },
        form::Key::Right => EditKey::Right {
            select: false,
            word: false,
        },
        form::Key::Home => EditKey::Home { select: false },
        form::Key::End => EditKey::End { select: false },
        _ => return None,
    })
}

impl FileDlg {
    /// Whether the dialog lays out with the shell's chrome: the look it was last drawn with
    /// ([`FileDlg::drawn_with`]) takes it.
    pub(super) fn glass(&self) -> bool {
        self.drawn.4.get()
    }

    /// The dialog follows `p`'s look and text units from here on, as [`FileDlg::drawn_with`]
    /// does, and a client at its opening size takes the new one. When the look takes the chrome
    /// and the last did not, or the other way round, its menus and lists close, the keyboard
    /// leaves a part the new layout lacks, and a search waits for the next look with the chrome
    /// while its folder shows. The folder, the selection, File name and the view stay. True when
    /// the layout changed.
    pub fn follow_look(&mut self, p: &Paint) -> bool {
        let (was, open, text) = (self.glass(), self.open_client(), self.text);
        self.drawn_with(p);
        // Each look has its own dialog font, so its text units differ at the same text size.
        self.text = p.text;
        if self.glass() != was {
            self.close_popups();
            self.chrome.nav.crumbs.focus_lost();
            // Blue and Classic have no search field to clear a filter with.
            if !self.glass() && !self.chrome.nav.search.text().is_empty() {
                self.set_search_aside();
                let kept = self.kept_view();
                self.chrome.nav.search.clear();
                self.searched();
                self.restore_view(kept);
            }
            if self.glass() {
                self.bring_search_back();
            }
            if matches!(
                self.focus,
                Focus::Address | Focus::Search | Focus::Commands | Focus::NavPane | Focus::Places
            ) || (self.focus == Focus::LookIn && self.glass())
            {
                self.focus = Focus::FileName;
            }
        } else if self.text == text {
            self.refit();
            return false;
        }
        if self.size == open {
            self.size = self.open_client();
        }
        self.grow_to_min();
        self.refit();
        true
    }

    /// Every menu, list and popup closes.
    pub(super) fn close_popups(&mut self) {
        self.context = None;
        self.complete.close();
        self.views_open = false;
        self.lookin.open = None;
        self.filetype.open = None;
        self.chrome.chevron = None;
        if let Some((f, _)) = &mut self.extra {
            f.dismiss();
        }
    }

    /// The least client under the chrome: the nav row whole, the band's rows, and a view of a
    /// header and three rows.
    pub(super) fn chrome_min(&self) -> (i32, i32) {
        let cm = self.drawn.0.get();
        let u = |v: i32| cm.text.len(v);
        let extra = (self.extra.iter())
            .flat_map(|(f, _)| f.items.iter().zip(&self.extra_widths))
            .map(|(it, w)| it.rect.x + w)
            .max()
            .map_or(0, |right| u(right - FIELD_X + FOOT_FIELD_X + FOOT_X));
        let w = navrow::min_width(&cm).max(u(SHELL_MIN_W)).max(extra);
        let h = navrow::height(&cm)
            + cm.rebar.closing
            + commandbar::height(&cm)
            + u(SHELL_LEAST)
            + self.band_h(&cm);
        (w, h)
    }

    fn band_h(&self, cm: &ControlMetrics) -> i32 {
        let rows = FOOT_TOP + FILENAME_H + FOOT_GAP + self.extra_h() + BUTTON_H + FOOT_BOTTOM;
        cm.text.len(rows)
    }

    /// The chrome's parts in client `r`, laid out without text.
    pub(super) fn chrome_frame(&self, r: Rect, cm: &ControlMetrics) -> Frame {
        let nav = Rect::new(r.x, r.y, r.width, navrow::height(cm));
        let bar = Rect::new(
            r.x,
            nav.bottom() + cm.rebar.closing,
            r.width,
            commandbar::height(cm),
        );
        let band_y = (r.bottom() - self.band_h(cm)).max(bar.bottom());
        let content = Rect::new(r.x, bar.bottom(), r.width, band_y - bar.bottom());
        let pane = self.chrome.pane.then(|| {
            let w = cm.text.len(PANE_W) + NAV_DIVIDER_W;
            Rect::new(r.x, content.y, w.min(r.width), content.height)
        });
        let view_x = pane.map_or(content.x, |p| p.right());
        let view = Rect::new(
            view_x - FIELD_PAD,
            content.y - FIELD_PAD,
            (content.right() - view_x + 2 * FIELD_PAD).max(0),
            content.height + 2 * FIELD_PAD,
        );
        Frame {
            nav,
            bar,
            content,
            pane,
            view,
            band_y,
        }
    }

    /// The chrome laid out with text, as the last layout for the keys.
    pub(super) fn chrome_parts(
        &self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        cm: &ControlMetrics,
    ) -> Layout {
        let frame = self.chrome_frame(r, cm);
        let nav = navrow::layout(frame.nav, cm);
        let bar = commandbar::layout(&self.chrome.bar, frame.bar, text, px, cm);
        let pane = frame
            .pane
            .map(|p| explorerbar::nav_layout(&pane_bar(p.width - NAV_DIVIDER_W), p));
        let tree = pane.map(|bl| treeview::layout(&self.chrome.tree, text, px, bl.body, cm));
        let lay = Layout {
            frame,
            nav,
            bar,
            pane,
            tree,
        };
        self.drawn.5.replace(Some(lay.clone()));
        lay
    }

    /// The last chrome layout, or one without text before the first.
    fn chrome_last(&self, r: Rect) -> Layout {
        if let Some(l) = self.drawn.5.borrow().as_ref() {
            return l.clone();
        }
        let cm = self.drawn.0.get();
        let frame = self.chrome_frame(r, &cm);
        let pane = frame
            .pane
            .map(|p| explorerbar::nav_layout(&pane_bar(p.width - NAV_DIVIDER_W), p));
        Layout {
            frame,
            nav: navrow::layout(frame.nav, &cm),
            bar: commandbar::Layout {
                bar: frame.bar,
                items: Vec::new(),
                more: None,
                views: None,
                pane: None,
                help: None,
                room: None,
            },
            pane,
            tree: pane.map(|bl| treeview::layout_without_text(&self.chrome.tree, bl.body, &cm)),
        }
    }

    /// The dialog's layout under the chrome: the band's rows from its top, the buttons at the
    /// client's foot, and none of Look in, the toolbar or the places bar.
    pub(super) fn chrome_layout(
        &self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        cm: &ControlMetrics,
    ) -> DlgLayout {
        let parts = self.chrome_parts(text, px, r, cm);
        let u = |v: i32| cm.text.len(v);
        let grow = line_growth(px) - line_growth(cm.text.base_px(px));
        let label_h = px as i32 + 2 + grow;
        let label_dy = u(LABEL_DY) - grow / 2;
        let row_y = parts.frame.band_y + u(FOOT_TOP);
        let field_x = r.x + u(FOOT_FIELD_X);
        let right = r.right() - u(FOOT_X);
        // In a narrow client File name keeps half the room the two share.
        let type_w = match self.has_types() {
            true => u(TYPE_W).min((right - field_x).max(0) / 2),
            false => 0,
        };
        let name_right = match self.has_types() {
            true => right - type_w - u(TYPE_GAP),
            false => right,
        };
        let filename = Rect::new(field_x, row_y, (name_right - field_x).max(0), u(FILENAME_H));
        let label_w = text.measure(
            &split_mnemonic(&filename_label(self.fields.mode)).0,
            false,
            px,
        );
        let filename_label = Rect::new(r.x + u(FOOT_X), row_y + label_dy, label_w, label_h);
        let type_field = Rect::new(right - type_w, row_y, type_w, u(FILETYPE_H));
        let filetype = self.filetype_layout(type_field, r, text, px, cm);

        let label_need = [&*self.accept_label(), &*cancel_label()]
            .map(|l| text.measure(&split_mnemonic(l).0, false, px) + u(6));
        let button_w = label_need.into_iter().fold(u(BUTTON_W), i32::max);
        let button_h = u(BUTTON_H);
        let buttons_y = r.bottom() - u(FOOT_BOTTOM) - button_h;
        let cancel = Rect::new(right - button_w, buttons_y, button_w, button_h);
        let accept = Rect::new(
            cancel.x - u(BUTTON_GAP) - button_w,
            buttons_y,
            button_w,
            button_h,
        );
        let none = Rect::default();
        DlgLayout {
            lookin_label: none,
            lookin: combo::layout(&self.lookin, none, cm),
            toolbar: none,
            toolbar_rects: vec![none; 4],
            places: none,
            places_rects: Vec::new(),
            filename_label,
            filename,
            accept,
            filetype_label: none,
            filetype,
            cancel,
            views: None,
            shell: self.drawn.2.get(&self.shell, parts.frame.view, cm),
            grip: super::layout::grip(r),
            chrome: Some(parts),
        }
    }

    /// Where the extra rows' form has its (0, 0) under the chrome: its `FIELD_X` on File name's
    /// field, its `EXTRA_Y` a row under File name.
    pub(super) fn chrome_extra_origin(&self, r: Rect) -> (i32, i32) {
        let cm = self.drawn.0.get();
        let u = |v: i32| cm.text.len(v);
        let band_y = self.chrome_frame(r, &cm).band_y;
        let top = band_y + u(FOOT_TOP + FILENAME_H + FOOT_GAP);
        (r.x + u(FOOT_FIELD_X) - u(FIELD_X), top - u(super::EXTRA_Y))
    }

    /// The right end of client `r`'s rows in the extra rows' form.
    pub(super) fn chrome_extra_end(&self, r: Rect, cm: &ControlMetrics) -> i32 {
        let u = |v: i32| cm.text.len(v);
        r.width - u(FOOT_X) - (u(FOOT_FIELD_X) - u(FIELD_X))
    }

    /// The menus' theme: the look the dialog was drawn with, at its text size.
    pub(super) fn menu_theme(&self, u: crate::theme::TextUnits) -> Theme {
        let mut theme = Theme {
            look: self.drawn.3.borrow().clone(),
            text: u,
            ..Theme::default()
        };
        theme.fonts.size_px = u.px(theme.fonts.size_px);
        theme
    }

    fn glyph(&self, g: CmdGlyph) -> Option<Canvas> {
        let theme = self.menu_theme(self.drawn.0.get().text);
        let px = MenuStyle::context(&theme, ContextBitmaps::Icons).icon_px();
        Some(cmdglyph::canvas(g, px, self.drawn.6.get().max(1)))
    }

    /// The rows of chrome menu `m`.
    pub(super) fn menu_rows(&self, m: Menu) -> Vec<Row> {
        let worn = |item: MenuItem, g: CmdGlyph| item.icon(self.glyph(g));
        match m {
            Menu::Organize => {
                let n = self.shell.selection.len();
                let mut rows = vec![
                    Row::Cmd(
                        MenuItem::item(&tr!("filedlg-menu-organize-new-folder")),
                        Cmd::NewFolder,
                    ),
                    Row::Separator,
                ];
                if self.fields.mode != DlgMode::Folder {
                    rows.extend([
                        Row::Cmd(
                            MenuItem::item(&tr!("filedlg-menu-select-all"))
                                .enabled(self.multi() && !self.shell.entries.is_empty())
                                .shortcut(Some("Ctrl+A".into())),
                            Cmd::SelectAll,
                        ),
                        Row::Separator,
                    ]);
                }
                let pane =
                    MenuItem::item(&tr!("filedlg-menu-navigation-pane")).checked(self.chrome.pane);
                rows.extend([
                    Row::Sub(
                        worn(
                            MenuItem::item(&tr!("filedlg-menu-layout")).submenu(true),
                            CmdGlyph::Layout,
                        ),
                        vec![(worn(pane, CmdGlyph::NavPane), Some(Cmd::TogglePane))],
                    ),
                    Row::Separator,
                    Row::Cmd(
                        worn(
                            MenuItem::item(&tr!("filedlg-menu-delete")).enabled(n > 0),
                            CmdGlyph::Delete,
                        ),
                        Cmd::Delete,
                    ),
                    Row::Cmd(
                        MenuItem::item(&tr!("filedlg-menu-rename")).enabled(n == 1),
                        Cmd::Rename,
                    ),
                ]);
                rows
            }
            Menu::Views => views_items()
                .into_iter()
                .map(|(label, mode)| {
                    let item = MenuItem::entry(label)
                        .radio(true)
                        .checked(mode == self.shell.mode);
                    Row::Cmd(worn(item, mode_glyph(mode)), Cmd::View(mode))
                })
                .collect(),
            Menu::More => {
                let l = self.drawn.5.borrow();
                let folded = l.as_ref().map_or(0..0, |l| self.chrome.bar.folded(&l.bar));
                (self.chrome.bar.left.get(folded).unwrap_or_default().iter())
                    .map(|item| {
                        let cmd = match item.command {
                            ORGANIZE => Cmd::Organize,
                            _ => Cmd::NewFolder,
                        };
                        Row::Cmd(MenuItem::entry(item.label.as_str()), cmd)
                    })
                    .collect()
            }
            Menu::Recent => self.recent_rows(),
            Menu::Chevron(i) => self.chevron_rows(i),
            Menu::Folded => self.folded_rows(),
        }
    }

    fn folder_row(&self, label: &str, id: FolderId, bold: bool) -> MenuItem {
        let icon = (self.chrome.seen.get(&id))
            .and_then(|(_, icon)| icon.clone())
            .or_else(|| self.folder_icon.clone());
        MenuItem::entry(label).bold(bold).icon(icon)
    }

    /// The places ahead, farthest first, the folder shown checked, then the places behind,
    /// nearest first.
    fn recent_rows(&self) -> Vec<Row> {
        let name =
            |id: FolderId| (self.chrome.seen.get(&id)).map_or_else(String::new, |(n, _)| n.clone());
        let ahead = self.forward.len();
        let mut rows: Vec<Row> = (self.forward.iter().enumerate())
            .skip(ahead.saturating_sub(RECENT_ROWS))
            .map(|(k, &id)| {
                let item = self.folder_row(&name(id), id, false);
                Row::Cmd(item, Cmd::Jump((ahead - k) as i32))
            })
            .collect();
        if let Some(id) = self.folder {
            let item = self.folder_row(&name(id), id, true).checked(true);
            rows.push(Row::Cmd(item, Cmd::Jump(0)));
        }
        let behind = self.history.len();
        rows.extend(
            (self.history.iter().enumerate().rev())
                .take(RECENT_ROWS)
                .map(|(k, &id)| {
                    let item = self.folder_row(&name(id), id, false);
                    Row::Cmd(item, Cmd::Jump(-((behind - k) as i32)))
                }),
        );
        rows
    }

    /// The folders under crumb `i`, the next crumb's bold, or "(Empty)" until the host answers.
    fn chevron_rows(&self, i: usize) -> Vec<Row> {
        let next = self.chrome.trail.get(i + 1).copied();
        let rows: Vec<Row> = match (self.chrome.chevron.as_ref(), self.chrome.trail.get(i)) {
            (Some((id, rows)), Some(at)) if id == at => (rows.iter())
                .map(|(label, id)| {
                    Row::Cmd(self.folder_row(label, *id, next == Some(*id)), Cmd::Go(*id))
                })
                .collect(),
            _ => Vec::new(),
        };
        if rows.is_empty() {
            let empty = MenuItem::entry(tr!("filedlg-chevron-empty")).enabled(false);
            return vec![Row::Cmd(empty, Cmd::Nothing)];
        }
        rows
    }

    /// The crumbs folded into «, nearest first.
    fn folded_rows(&self) -> Vec<Row> {
        (0..self.drawn.7.get())
            .rev()
            .filter_map(|i| {
                let c = self.chrome.nav.crumbs.crumbs.get(i)?;
                let id = *self.chrome.trail.get(i)?;
                Some(Row::Cmd(self.folder_row(&c.label, id, false), Cmd::Go(id)))
            })
            .collect()
    }

    /// The listing just set: the crumbs, the recent places' name for it, the search's cue and
    /// the pane's selection follow it. `same` is a relist of the folder shown.
    pub(super) fn chrome_listed(&mut self, same: bool) {
        let Some(folder) = self.folder else {
            return;
        };
        let at = (self.crumbs.iter().rposition(|c| c.id == folder))
            .unwrap_or(self.crumbs.len().saturating_sub(1));
        let (label, icon) = match self.crumbs.get(at) {
            Some(c) => (c.label.clone(), c.icon.clone()),
            None => (String::new(), None),
        };
        let icon = icon.or_else(|| self.folder_icon.clone());
        self.chrome
            .seen
            .insert(folder, (label.clone(), icon.clone()));
        if !same {
            let rows = chain(&self.crumbs, at);
            self.chrome.trail = rows.iter().map(|&i| self.crumbs[i].id).collect();
            let crumbs = (rows.iter())
                .map(|&i| breadcrumb::Crumb {
                    label: self.crumbs[i].label.clone(),
                    target: self.crumbs[i].id.to_string(),
                })
                .collect();
            if self.chrome.place_text.is_empty() {
                self.chrome.place_text = label.clone();
            }
            let text = std::mem::take(&mut self.chrome.place_text);
            self.chrome.nav.crumbs.set_place(crumbs, icon, &text);
            self.chrome.nav.search.set_cue(&label);
            if self.focus == Focus::Address {
                self.focus = Focus::Shell;
            }
        }
        self.sync_pane();
    }

    /// The address's text in edit mode for the folder shown: its path, as the host words it.
    pub fn set_place_text(&mut self, text: &str) {
        let crumbs = &mut self.chrome.nav.crumbs;
        if crumbs.editing() {
            self.chrome.place_text = text.to_string();
            return;
        }
        let icon = crumbs.icon().cloned();
        let shown = std::mem::take(&mut crumbs.crumbs);
        let searching = crumbs.searching;
        crumbs.set_place(shown, icon, text);
        crumbs.searching = searching;
    }

    /// Folder `id` renamed `label` ([`FileDlg::rename_crumb`]): its name among the places seen,
    /// its address segments (or, while shown, the search's crumb and cue) follow. True when one
    /// changed.
    pub(super) fn chrome_renamed(&mut self, id: FolderId, label: &str) -> bool {
        let mut changed = false;
        if let Some((seen, _)) = self.chrome.seen.get_mut(&id)
            && seen != label
        {
            *seen = label.to_string();
            changed = true;
        }
        let crumbs = &mut self.chrome.nav.crumbs;
        let new = match crumbs.searching {
            true => tr!("filedlg-search-results", place = label),
            false => label.to_string(),
        };
        let target = id.to_string();
        for c in (crumbs.crumbs.iter_mut()).filter(|c| c.target == target && c.label != new) {
            c.label = new.clone();
            changed = true;
        }
        if self.folder == Some(id) {
            self.chrome.nav.search.set_cue(label);
        }
        changed
    }

    /// The crumbs' place icon: the deepest crumb's own, else the folder icon.
    pub(super) fn sync_crumb_icon(&mut self) {
        let Some(folder) = self.folder else {
            return;
        };
        let icon = (self.crumbs.iter().rev().find(|c| c.id == folder))
            .and_then(|c| c.icon.clone())
            .or_else(|| self.folder_icon.clone());
        if let Some((_, worn)) = self.chrome.seen.get_mut(&folder) {
            *worn = icon.clone();
        }
        self.chrome.nav.crumbs.edit.combo.icon = icon;
    }

    /// The drives the navigation pane lists under the place at `computer`, which lists none
    /// without it.
    pub fn set_drives(&mut self, computer: Option<usize>, drives: Vec<NavDrive>) {
        if (self.chrome.computer, &self.chrome.drives) == (computer, &drives) {
            return;
        }
        (self.chrome.computer, self.chrome.drives) = (computer, drives);
        self.build_pane();
    }

    /// The navigation pane's icon for each place, in the order `new` took the places.
    pub fn set_pane_icons(&mut self, icons: Vec<Option<Canvas>>) {
        if self.chrome.pane_icons == icons {
            return;
        }
        self.chrome.pane_icons = icons;
        self.build_pane();
    }

    /// Whether the dialog shows the shell's chrome: the look it follows takes it
    /// ([`FileDlg::follow_look`]).
    pub fn has_chrome(&self) -> bool {
        self.glass()
    }

    /// The icon the navigation pane's Favorites heading wears.
    pub fn set_favorites_icon(&mut self, icon: Option<Canvas>) {
        self.chrome.favorites_icon = icon;
        self.build_pane();
    }

    /// The pane's rows from the places, the drives and the heading's icon, its scroll and the
    /// rows open kept.
    pub(super) fn build_pane(&mut self) {
        let icons = &self.chrome.pane_icons;
        let place = |i: usize, p: &crate::controls::placesbar::Place| Node {
            label: p.label.clone(),
            icon: icons.get(i).cloned().flatten(),
            id: i as u64,
            greyed: !p.enabled,
            ..Node::default()
        };
        let places = &self.places.places;
        let computer = self.chrome.computer.filter(|&i| i < places.len());
        let favorites: Vec<Node> = (places.iter().enumerate())
            .filter(|(i, p)| Some(*i) != computer && !p.pinned)
            .chain(places.iter().enumerate().filter(|(_, p)| p.pinned))
            .map(|(i, p)| place(i, p))
            .collect();
        let was = |id: u64| {
            (self.chrome.tree.roots.iter())
                .find(|n| n.id == id)
                .is_none_or(|n| n.expanded)
        };
        let mut roots = vec![Node {
            label: tr!("filedlg-favorites"),
            icon: self.chrome.favorites_icon.clone(),
            has_children: !favorites.is_empty(),
            expanded: was(HEADING),
            children: favorites,
            id: HEADING,
            ..Node::default()
        }];
        if let Some(i) = computer {
            let drives: Vec<Node> = (self.chrome.drives.iter().enumerate())
                .map(|(k, d)| Node {
                    label: d.label.clone(),
                    icon: d.icon.clone(),
                    id: DRIVE + k as u64,
                    ..Node::default()
                })
                .collect();
            roots.push(Node {
                has_children: !drives.is_empty(),
                expanded: was(i as u64),
                children: drives,
                ..place(i, &places[i])
            });
        }
        let old = &mut self.chrome.tree;
        let mut tree = TreeView::new(roots, Style::Nav);
        (tree.top, tree.left) = (old.top, old.left);
        tree.expanders = std::mem::take(&mut old.expanders);
        *old = tree;
        self.sync_pane();
    }

    /// The pane selects the row of the folder shown: a place's, else a drive's.
    pub(super) fn sync_pane(&mut self) {
        let shown = self.folder;
        let place = shown.and_then(|f| self.place_folders.iter().position(|p| *p == Some(f)));
        let drive = shown.and_then(|f| self.chrome.drives.iter().position(|d| d.id == f));
        let want = match (place, drive) {
            (Some(i), _) => Some(i as u64),
            (None, Some(k)) => Some(DRIVE + k as u64),
            (None, None) => None,
        };
        let tree = &mut self.chrome.tree;
        tree.selected = want.and_then(|id| {
            (tree.roots.iter().enumerate()).find_map(|(r, n)| {
                if n.id == id {
                    return Some(vec![r]);
                }
                let k = n.children.iter().position(|c| c.id == id)?;
                Some(vec![r, k])
            })
        });
    }

    /// The listing just set narrows to the search's names; a new folder ends the search.
    pub(super) fn narrow_listing(&mut self, same: bool) {
        self.chrome.unsearched = None;
        if !same && !self.chrome.nav.search.text().is_empty() {
            self.chrome.nav.search.clear();
            self.search_crumbs(false);
        }
        self.narrow_to_search();
        self.note_misses();
    }

    /// Narrows the view to the names the search's text matches ([`glob::name_matches`]), keeping
    /// the whole listing to come back to; false with no text.
    fn narrow_to_search(&mut self) -> bool {
        let text = self.chrome.nav.search.text().to_string();
        if text.is_empty() {
            return false;
        }
        let all = std::mem::take(&mut self.shell.entries);
        let hits = all
            .iter()
            .filter(|e| glob::name_matches(&text, &e.name, false));
        self.shell.set_entries(hits.cloned().collect());
        self.chrome.unsearched = Some(all);
        true
    }

    /// A search that keeps no name says so in place of the view's items.
    pub(super) fn note_misses(&mut self) {
        let missed = self.chrome.unsearched.is_some() && self.shell.entries.is_empty();
        self.shell.note = missed.then(|| shellview::Note {
            text: shellview::no_match(),
            ..Default::default()
        });
    }

    /// The search's text changed: Enter's search ends, the view narrows to the names matching
    /// it, from the whole listing, nothing selected, and the crumbs name the search. A search
    /// emptied, or one whose results the folder's listing replaced, asks for the folder again,
    /// for what came back while hidden.
    pub(super) fn searched(&mut self) -> Event {
        let ended = self.end_found();
        if let Some(mut all) = self.chrome.unsearched.take() {
            let mut seen: HashMap<String, shellview::Entry> = (self.shell.entries.drain(..))
                .map(|e| (e.name.clone(), e))
                .collect();
            for e in &mut all {
                if let Some(s) = seen.remove(&e.name) {
                    *e = s;
                }
            }
            self.shell.set_entries(all);
        }
        let searching = self.narrow_to_search();
        self.search_crumbs(searching);
        self.note_misses();
        self.shell.selection.set_only(None);
        self.shell.edit = None;
        (self.shell.top, self.shell.left) = (0, 0);
        self.marquee = None;
        match searching && !ended {
            true => Event::Redraw,
            false => Event::Refresh,
        }
    }

    /// The crumbs while a search narrows the view: one segment naming it, behind the magnifier.
    fn search_crumbs(&mut self, searching: bool) {
        let crumbs = &mut self.chrome.nav.crumbs;
        if crumbs.searching == searching {
            return;
        }
        let place = (self.folder)
            .and_then(|f| self.chrome.seen.get(&f))
            .map_or_else(String::new, |(n, _)| n.clone());
        crumbs.crumbs = match searching {
            true => vec![breadcrumb::Crumb {
                label: tr!("filedlg-search-results", place = place),
                target: self.folder.unwrap_or_default().to_string(),
            }],
            false => {
                let at = self
                    .folder
                    .and_then(|f| self.crumbs.iter().rposition(|c| c.id == f));
                let rows = at.map_or_else(Vec::new, |at| chain(&self.crumbs, at));
                (rows.iter())
                    .map(|&i| breadcrumb::Crumb {
                        label: self.crumbs[i].label.clone(),
                        target: self.crumbs[i].id.to_string(),
                    })
                    .collect()
            }
        };
        crumbs.searching = searching;
        (crumbs.hot, crumbs.pressed, crumbs.open_menu) = (None, None, None);
        if searching {
            self.chrome.trail.clear();
            self.chrome.trail.extend(self.folder);
        } else {
            let at = self
                .folder
                .and_then(|f| self.crumbs.iter().rposition(|c| c.id == f));
            let rows = at.map_or_else(Vec::new, |at| chain(&self.crumbs, at));
            self.chrome.trail = rows.iter().map(|&i| self.crumbs[i].id).collect();
        }
    }

    /// The host's subfolders of `id` for the chevron menu: taken only while the chevron that
    /// asked for them is open on that folder. True when the menu took them.
    pub fn set_chevron(&mut self, id: FolderId, rows: Vec<(String, FolderId)>) -> bool {
        let open = match self.context.as_ref().and_then(|c| c.menu) {
            Some(Menu::Chevron(i)) => self.chrome.trail.get(i).copied(),
            _ => None,
        };
        if open != Some(id) {
            return false;
        }
        self.chrome.chevron = Some((id, rows));
        if let Some(c) = &mut self.context {
            c.placed = [None; 2];
            c.hot = [None; 2];
        }
        true
    }

    /// Opens chrome menu `m` with its corner at the foot of `under`.
    pub(super) fn open_menu(&mut self, m: Menu, under: Rect, keys: bool) {
        self.open_context(false, (under.x, under.bottom()), keys);
        let items: Vec<MenuItem> = self.menu_rows(m).iter().map(Row::item).collect();
        let first = crate::controls::menu::step_selection(
            &items,
            None,
            1,
            crate::controls::menu::KeyStops::Enabled,
        );
        if let Some(c) = &mut self.context {
            c.menu = Some(m);
            c.hot[0] = if keys { first } else { None };
        }
    }

    /// The chevron after crumb `i` opens: on the last crumb with the folders the view lists,
    /// on any other once the host lists them.
    fn open_chevron(&mut self, i: usize, under: Rect, keys: bool) -> Event {
        let Some(&id) = self.chrome.trail.get(i) else {
            return Event::None;
        };
        let last = i + 1 == self.chrome.trail.len();
        let listed = (self.chrome.unsearched.as_ref())
            .unwrap_or(&self.shell.entries)
            .iter()
            .filter(|e| e.is_dir && !e.link)
            .map(|e| (e.name.clone(), e.id))
            .collect();
        self.chrome.chevron = last.then_some((id, listed));
        self.open_menu(Menu::Chevron(i), under, keys);
        match last {
            true => Event::Redraw,
            false => Event::NeedChevron(id),
        }
    }

    /// Back or ahead `steps` places at once, from the recent places: the places passed move to
    /// the other stack.
    pub(super) fn jump(&mut self, steps: i32) -> Event {
        if steps == 0 {
            return Event::Redraw;
        }
        let Some(current) = self.folder else {
            return Event::None;
        };
        let stacks = (self.history.clone(), self.forward.clone());
        let (from, to) = match steps < 0 {
            true => (&mut self.history, &mut self.forward),
            false => (&mut self.forward, &mut self.history),
        };
        let n = steps.unsigned_abs() as usize;
        if n > from.len() {
            return Event::None;
        }
        to.push(current);
        for _ in 1..n {
            if let Some(id) = from.pop() {
                to.push(id);
            }
        }
        let Some(target) = from.pop() else {
            return Event::None;
        };
        self.pending = Some(Pending::Jump);
        self.before_nav = Some((target, stacks.0, stacks.1));
        self.sync_toolbar();
        Event::NeedListing(target)
    }

    /// New folder, from the command bar or Organize: the search ends first, so the folder shows.
    pub(super) fn new_folder(&mut self) -> Event {
        if !self.chrome.nav.search.text().is_empty() {
            self.chrome.nav.search.clear();
            self.searched();
        }
        Event::CreateFolder(tr!("filedlg-new-folder"))
    }

    /// A menu, a dropped list or the rename box is open.
    pub(super) fn popup_open(&self) -> bool {
        self.context.is_some()
            || self.shell.edit.is_some()
            || self.views_open
            || self.lookin.open.is_some()
            || self.filetype.open.is_some()
            || self.extra_list_open()
    }

    /// A left press on the chrome, File name or the open rename box, with the text the dialog is
    /// drawn with: what [`FileDlg::click_at`] does for the other parts. An open popup, or a
    /// completion row pressed, goes to `click_at` first; a press here closes the completion list,
    /// then reaches the part. `None` for a press on any other part.
    pub fn press_with(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        hit: Option<Hit>,
        click: Click,
        shift: bool,
    ) -> Option<Event> {
        if let (None, Some((_, ed)), Some(Hit::Rename(at))) =
            (&self.context, &mut self.shell.edit, hit)
        {
            self.rename_press.press(ed, at, click, shift);
            self.complete.close();
            return Some(Event::Redraw);
        }
        if self.popup_open() {
            return None;
        }
        if let Some(Hit::FileName) = hit {
            let at = self.name_at(text, px, r, click.x);
            self.name_press.press(&mut self.filename, at, click, shift);
            self.complete.close();
            self.focus = Focus::FileName;
            return Some(self.left_address(Event::Redraw));
        }
        if !self.glass() {
            return None;
        }
        let hit = hit.filter(|h| matches!(h, Hit::Nav(_) | Hit::Commands(_) | Hit::NavPane(_)))?;
        self.complete.close();
        let cm = self.drawn.0.get();
        let lay = self.chrome_parts(text, px, r, &cm);
        let ev = match hit {
            Hit::Nav(h) => self.nav_press(h, click.x, shift, &lay, text, px, &cm),
            Hit::Commands(h) => self.bar_press(h, &lay),
            Hit::NavPane(h) => self.pane_press(h, &lay),
            _ => return None,
        };
        Some(self.left_address(ev))
    }

    /// The text a pick in the focused field ([`FileDlg::focused_edit`]) settled on, for the host
    /// to offer as the primary selection on the left release and Shift's key-up.
    pub fn settle_pick(&mut self) -> Option<String> {
        let nav = &mut self.chrome.nav;
        let edit = if let Some((_, ed)) = &mut self.shell.edit {
            ed
        } else {
            match self.focus {
                Focus::FileName => &mut self.filename,
                Focus::Address => nav.crumbs.edit.combo.edit.as_mut()?,
                Focus::Search => &mut nav.search.edit,
                _ => return None,
            }
        };
        edit.settle_pick()
    }

    /// A middle press at (`x`, `y`) on a text field: the caret moves to the press, the field
    /// takes the keyboard and the primary selection's text is asked for, which [`FileDlg::paste`]
    /// puts in. The rename box when it is open, else File name, the address while it edits, or
    /// the search. `false` anywhere else, or over an open menu.
    pub fn middle_press(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        hit: Option<Hit>,
        x: i32,
    ) -> bool {
        if let Some((_, ed)) = &mut self.shell.edit {
            let Some(Hit::Rename(at)) = hit else {
                return false;
            };
            if !ed.press_middle(at) {
                return false;
            }
            self.ask_paste();
            return true;
        }
        if self.popup_open() {
            return false;
        }
        let focus = match hit {
            Some(Hit::FileName) => {
                let at = self.name_at(text, px, r, x);
                if !self.filename.press_middle(at) {
                    return false;
                }
                Focus::FileName
            }
            Some(Hit::Nav(h)) if self.glass() => {
                let cm = self.drawn.0.get();
                let lay = self.chrome_parts(text, px, r, &cm);
                let nav = &mut self.chrome.nav;
                let (search, address) = (&mut nav.search, &mut nav.crumbs.edit);
                match navrow::press_middle(search, address, h, x, &lay.nav, text, px, &cm) {
                    Some(navrow::Focus::Address) => Focus::Address,
                    Some(navrow::Focus::Search) => Focus::Search,
                    None => return false,
                }
            }
            _ => return false,
        };
        self.complete.close();
        self.focus = focus;
        self.left_address(Event::None);
        self.ask_paste();
        true
    }

    /// The keyboard left the address: its edit ends.
    pub(super) fn left_address(&mut self, ev: Event) -> Event {
        if self.focus != Focus::Address && self.chrome.nav.crumbs.focus_lost() {
            return match ev {
                Event::None => Event::Redraw,
                ev => ev,
            };
        }
        ev
    }

    #[expect(clippy::too_many_arguments)]
    fn nav_press(
        &mut self,
        h: navrow::Hit,
        x: i32,
        extend: bool,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> Event {
        if let navrow::Hit::Field(fh) = h {
            let edit = &mut self.chrome.nav.crumbs.edit;
            let al = crate::controls::addressbar::field_layout(edit, lay.nav.address, cm);
            return match edit.click(fh, x, extend, &al, text, px, 1) {
                crate::controls::addressbar::Event::Navigate(t) => self.go_typed(t),
                crate::controls::addressbar::Event::None => Event::None,
                _ => Event::Redraw,
            };
        }
        let ev = self.chrome.nav.press(h, x, extend, &lay.nav, text, px, cm);
        self.chrome.nav.menu_closed();
        if self.chrome.nav.crumbs.editing() {
            self.focus = Focus::Address;
            return Event::Redraw;
        }
        match ev {
            navrow::Event::SearchFocus => {
                if self.focus != Focus::Search {
                    self.chrome.nav.search.focus();
                }
                self.focus = Focus::Search;
                Event::Redraw
            }
            navrow::Event::EditAddress => {
                self.focus = Focus::Address;
                self.chrome.nav.crumbs.start_edit();
                Event::Redraw
            }
            ev => {
                if matches!(self.focus, Focus::Address | Focus::Search) {
                    self.focus = Focus::Shell;
                }
                match ev {
                    navrow::Event::Recent(under) => {
                        self.open_menu(Menu::Recent, under, false);
                        Event::Redraw
                    }
                    navrow::Event::Crumb(breadcrumb::Event::OpenChevron(i)) => {
                        let bl = self.chrome.nav.crumbs_layout(&lay.nav, text, px, cm);
                        let seg = bl.segments.iter().find(|s| s.crumb == i);
                        let under = seg.map_or(bl.overflow, |s| s.chevron);
                        self.open_chevron(i, under, false)
                    }
                    navrow::Event::Crumb(breadcrumb::Event::OpenOverflow) => {
                        let bl = self.chrome.nav.crumbs_layout(&lay.nav, text, px, cm);
                        self.drawn.7.set(bl.folded);
                        self.open_menu(Menu::Folded, bl.overflow, false);
                        Event::Redraw
                    }
                    navrow::Event::None => Event::None,
                    _ => Event::Redraw,
                }
            }
        }
    }

    fn bar_press(&mut self, h: commandbar::Hit, lay: &Layout) -> Event {
        use commandbar::Hit as B;
        let slot = |i: usize| lay.bar.items.get(i).map(|s| s.main);
        match h {
            B::Item(i) if self.chrome.bar.left.get(i).map(|it| it.command) == Some(ORGANIZE) => {
                match slot(i) {
                    Some(under) => {
                        self.open_menu(Menu::Organize, under, false);
                        Event::Redraw
                    }
                    None => Event::None,
                }
            }
            B::ViewsDrop => match lay.bar.views {
                Some((cycle, _)) => {
                    self.open_menu(Menu::Views, cycle, false);
                    Event::Redraw
                }
                None => Event::None,
            },
            B::More => match lay.bar.more {
                Some(under) => {
                    self.open_menu(Menu::More, under, false);
                    Event::Redraw
                }
                None => Event::None,
            },
            B::Help => Event::None,
            h => {
                self.chrome.bar.pressed = Some(h);
                Event::Redraw
            }
        }
    }

    fn pane_press(&mut self, h: treeview::Hit, lay: &Layout) -> Event {
        let Some(tl) = lay.tree else {
            return Event::None;
        };
        // A greyed row refuses the click, as a greyed place tile does.
        if let treeview::Hit::Row(i) = h
            && !self.chrome.tree.pickable(i)
        {
            return Event::None;
        }
        self.focus = Focus::NavPane;
        let tree = &mut self.chrome.tree;
        match h {
            treeview::Hit::Expander(i) => {
                tree.toggle(i, &tl);
                Event::Redraw
            }
            treeview::Hit::Row(i) => {
                tree.click_row(i, &tl);
                self.open_pane_row()
            }
            treeview::Hit::VBar(b) => {
                let by = self.press_scrollbar(Bar::Pane, Axis::Vertical, b);
                (self.chrome.tree).scroll(by.by(1, tl.rows as i64), &tl);
                Event::Redraw
            }
            treeview::Hit::HBar(b) => {
                let by = self.press_scrollbar(Bar::Pane, Axis::Horizontal, b);
                let by = by.by(NUDGE as i64, tl.body.width as i64);
                (self.chrome.tree).hscroll(by as i32, &tl);
                Event::Redraw
            }
            _ => Event::Redraw,
        }
    }

    /// The pane's selected row opens: a place as its tile would, a drive's folder.
    fn open_pane_row(&mut self) -> Event {
        let tree = &self.chrome.tree;
        let Some(id) = tree
            .selected
            .as_deref()
            .and_then(|p| tree.node(p))
            .map(|n| n.id)
        else {
            return Event::Redraw;
        };
        match pane_row(id) {
            PaneRow::Heading => Event::Redraw,
            PaneRow::Place(i) => match self.places.places.get(i) {
                Some(p) if p.enabled => {
                    self.places.pick(i);
                    Event::NeedPlace(i)
                }
                _ => Event::Redraw,
            },
            PaneRow::Drive(k) => match self.chrome.drives.get(k) {
                Some(d) => Event::NeedListing(d.id),
                None => Event::Redraw,
            },
        }
    }

    /// A right press on the pane: a pinned place's row opens its menu.
    pub(super) fn pane_context(&mut self, h: treeview::Hit, at: (i32, i32)) -> Event {
        let treeview::Hit::Row(i) = h else {
            return Event::None;
        };
        let rows = self.chrome.tree.visible();
        let id = rows
            .get(i)
            .and_then(|r| self.chrome.tree.node(&r.path))
            .map(|n| n.id);
        match id.map(pane_row) {
            Some(PaneRow::Place(p)) if self.places.places.get(p).is_some_and(|p| p.pinned) => {
                self.focus = Focus::NavPane;
                self.open_place_context(p, at, false);
                Event::Redraw
            }
            _ => Event::None,
        }
    }

    /// The button came up at (`x`, `y`) after a press the chrome or the dialog holds: Back,
    /// Forward, a crumb, Refresh and the clear button fire over the part they went down on, as
    /// do New folder and the Views icon. Then [`FileDlg::release`].
    pub fn release_with(&mut self, text: &TextRenderer, px: u32, r: Rect, x: i32, y: i32) -> Event {
        if !self.glass() {
            return self.release();
        }
        let cm = self.drawn.0.get();
        if self.chrome.nav.held().is_some() {
            let lay = self.chrome_parts(text, px, r, &cm);
            return match self.chrome.nav.release(&lay.nav, text, px, &cm, x, y) {
                Some(navrow::Event::Back) => self.nav(crate::pointer::Nav::Back),
                Some(navrow::Event::Forward) => self.nav(crate::pointer::Nav::Forward),
                Some(navrow::Event::Crumb(breadcrumb::Event::Go(t))) => match t.parse() {
                    Ok(id) => Event::NeedListing(id),
                    Err(_) => Event::Redraw,
                },
                Some(navrow::Event::Crumb(breadcrumb::Event::Refresh)) => Event::Refresh,
                Some(navrow::Event::SearchCleared) => self.searched(),
                _ => Event::Redraw,
            };
        }
        if let Some(held) = self.chrome.bar.pressed.take() {
            let lay = self.chrome_parts(text, px, r, &cm);
            if commandbar::hit(&self.chrome.bar, &lay.bar, x, y) != Some(held) {
                return Event::Redraw;
            }
            return self.run_bar(held);
        }
        self.release()
    }

    /// A command bar part fires.
    fn run_bar(&mut self, h: commandbar::Hit) -> Event {
        match h {
            commandbar::Hit::Item(i) => match self.chrome.bar.left.get(i).map(|it| it.command) {
                Some(NEW_FOLDER) => self.new_folder(),
                _ => Event::Redraw,
            },
            commandbar::Hit::ViewsCycle => {
                self.pick_view(next_mode(self.shell.mode));
                Event::Redraw
            }
            _ => Event::Redraw,
        }
    }

    /// The pointer at (`x`, `y`) over the chrome: its parts light, and the pane's expanders show
    /// while it is over the pane. True when one changed.
    pub(super) fn chrome_motion(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        x: i32,
        y: i32,
    ) -> bool {
        if !self.glass() {
            return false;
        }
        let cm = self.drawn.0.get();
        let lay = self.chrome_parts(text, px, r, &cm);
        let editing = self.chrome.nav.crumbs.editing();
        let mut lit = (self.chrome.nav).hover(&lay.nav, editing, text, px, &cm, x, y);
        let hot = commandbar::hit(&self.chrome.bar, &lay.bar, x, y)
            .filter(|h| *h != commandbar::Hit::Help);
        lit |= std::mem::replace(&mut self.chrome.bar.hot, hot) != hot;
        if let Some(tl) = lay.tree {
            let tree = &mut self.chrome.tree;
            lit |= tree.hover(&tl, text, px, x, y);
            lit |= self.show_expanders(tl.frame.contains(x, y) || self.focus == Focus::NavPane);
        }
        lit
    }

    /// The pane's expanders show, or go, at once.
    fn show_expanders(&mut self, shown: bool) -> bool {
        let tree = &mut self.chrome.tree;
        let was = tree.expanders.level();
        let now = Instant::now();
        tree.show_expanders(shown, now);
        tree.tick_expanders(now + Duration::from_secs(2));
        tree.expanders.level() != was
    }

    /// The pointer left the window.
    pub(super) fn chrome_leave(&mut self) -> bool {
        let mut lit = self.chrome.nav.leave();
        lit |= self.chrome.bar.hot.take().is_some();
        lit |= self.chrome.tree.unhover();
        lit | self.show_expanders(self.focus == Focus::NavPane)
    }

    /// The chrome's part at (`x`, `y`) in client `r`.
    pub(super) fn chrome_hit(
        &self,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        x: i32,
        y: i32,
    ) -> Option<Hit> {
        let cm = self.drawn.0.get();
        let nav = &self.chrome.nav;
        let field = nav.crumbs.editing().then_some(&nav.crumbs.edit);
        if let Some(h) = navrow::hit(nav, &lay.nav, field, text, px, &cm, x, y) {
            return Some(Hit::Nav(h));
        }
        if lay.frame.bar.contains(x, y) {
            return commandbar::hit(&self.chrome.bar, &lay.bar, x, y).map(Hit::Commands);
        }
        let tl = lay.tree.filter(|t| t.frame.contains(x, y))?;
        Some(Hit::NavPane(self.chrome.tree.hit(&tl, x, y)))
    }

    /// A key the chrome's part with the keyboard takes: the address's and the search's editing,
    /// the command bar's arrows and the pane's. `None` for a key it leaves to the dialog.
    pub(super) fn chrome_key(&mut self, key: &form::Key, r: Rect) -> Option<Event> {
        match self.focus {
            Focus::Address => Some(self.address_key(key.clone())),
            Focus::Search => self.search_key(key.clone()),
            Focus::Commands => self.bar_key(key, r),
            Focus::NavPane => self.pane_key(key, r),
            _ => None,
        }
    }

    fn address_key(&mut self, key: form::Key) -> Event {
        let crumbs = &mut self.chrome.nav.crumbs;
        let ev = match crumbs.list_key(&key) {
            Some(ev) => ev,
            None => match edit_key(key) {
                Some(ek) => crumbs.key(ek),
                None => return Event::None,
            },
        };
        let left = !crumbs.editing();
        match ev {
            breadcrumb::Event::Go(t) => self.go_typed(t),
            _ if left => {
                self.focus = Focus::Shell;
                Event::Redraw
            }
            breadcrumb::Event::None => Event::None,
            _ => Event::Redraw,
        }
    }

    /// A path typed into the address goes where the host finds it; the keyboard goes to the view.
    fn go_typed(&mut self, typed: String) -> Event {
        self.focus = Focus::Shell;
        self.chrome.nav.crumbs.focus_lost();
        match typed.trim() {
            "" => Event::Redraw,
            t => Event::GoTo(t.to_string()),
        }
    }

    fn search_key(&mut self, key: form::Key) -> Option<Event> {
        let search = &mut self.chrome.nav.search;
        match key {
            form::Key::Escape if !search.text().is_empty() => {
                search.clear();
                Some(self.searched())
            }
            form::Key::Escape => Some(Event::Cancel),
            form::Key::Enter if !search.text().trim().is_empty() => {
                let text = search.text().to_string();
                Some(self.deep_search(&text))
            }
            // File name may still name an entry the search hides.
            form::Key::Enter if !search.text().is_empty() => Some(Event::None),
            form::Key::Enter => None,
            key => {
                let ek = edit_key(key)?;
                let was = search.text().to_string();
                search.key(ek);
                Some(match search.text() == was {
                    true => Event::Redraw,
                    false => self.searched(),
                })
            }
        }
    }

    fn bar_key(&mut self, key: &form::Key, r: Rect) -> Option<Event> {
        use commandbar::Key as K;
        let k = match key {
            form::Key::Left | form::Key::Up => K::Prev,
            form::Key::Right => K::Next,
            form::Key::Home => K::First,
            form::Key::End => K::Last,
            form::Key::Enter | form::Key::Space => K::Activate,
            form::Key::Down | form::Key::Drop => K::Drop,
            form::Key::Edit(ek) => match form::flat_key(ek) {
                Some(k) => return self.bar_key(&k, r),
                None => return Some(Event::None),
            },
            _ => return None,
        };
        let lay = self.chrome_last(r);
        let Some(part) = self.chrome.bar.key(k, &lay.bar) else {
            return Some(Event::Redraw);
        };
        let under = |r: Option<Rect>| r.unwrap_or(lay.frame.bar);
        Some(match part {
            commandbar::Hit::Item(i)
                if self.chrome.bar.left.get(i).map(|it| it.command) == Some(ORGANIZE) =>
            {
                self.open_menu(
                    Menu::Organize,
                    under(lay.bar.items.get(i).map(|s| s.main)),
                    true,
                );
                Event::Redraw
            }
            commandbar::Hit::ViewsDrop => {
                self.open_menu(Menu::Views, under(lay.bar.views.map(|v| v.0)), true);
                Event::Redraw
            }
            commandbar::Hit::More => {
                self.open_menu(Menu::More, under(lay.bar.more), true);
                Event::Redraw
            }
            part => self.run_bar(part),
        })
    }

    fn pane_key(&mut self, key: &form::Key, r: Rect) -> Option<Event> {
        let lay = self.chrome_last(r);
        let tl = lay.tree?;
        let tree = &mut self.chrome.tree;
        let key = match key {
            form::Key::Edit(ek) => form::flat_key(ek)?,
            k => k.clone(),
        };
        Some(match key {
            form::Key::Up | form::Key::Down => {
                let step = if matches!(key, form::Key::Up) { -1 } else { 1 };
                match tree.step(step, &tl) {
                    true => Event::Redraw,
                    false => Event::None,
                }
            }
            form::Key::Right => {
                tree.expand_selected(&tl);
                Event::Redraw
            }
            form::Key::Left => match tree.collapse_selected(&tl) {
                true => Event::Redraw,
                false => Event::None,
            },
            form::Key::Enter | form::Key::Space => self.open_pane_row(),
            _ => return None,
        })
    }

    /// The chrome's shortcuts: Alt+D and F4 edit the address, Ctrl+E and Ctrl+F take the search.
    pub(super) fn chrome_shortcut(&mut self, sym: u32, ctrl: bool, alt: bool) -> Option<Event> {
        if !self.glass() {
            return None;
        }
        let letter = |c: char| char::from_u32(sym | 0x20) == Some(c);
        // The band's fields keep F4 for their own lists.
        let band = matches!(self.focus, Focus::FileName | Focus::FileType | Focus::Extra);
        let f4 = sym == crate::textedit::keysym::F4 && !alt && !ctrl && !band;
        if f4 || (alt && !ctrl && letter('d')) {
            self.focus = Focus::Address;
            self.chrome.nav.crumbs.start_edit();
            return Some(Event::Redraw);
        }
        if ctrl && !alt && (letter('e') || letter('f')) {
            if self.focus != Focus::Search {
                self.chrome.nav.search.focus();
            }
            self.focus = Focus::Search;
            return Some(self.left_address(Event::Redraw));
        }
        None
    }

    /// Draws the chrome and the band behind the dialog's own band rows.
    pub(super) fn draw_chrome(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        p: &Paint,
        r: Rect,
        lay: &DlgLayout,
        px: u32,
    ) {
        let Some(ch) = &lay.chrome else {
            return;
        };
        let s = p.s;
        let cm = self.drawn.0.get();
        c.fill_rect(r.scaled(s), p.cs.button_face);
        let band = crate::look::widgets::draw_dialog_band(c, p, r.scaled(s), ch.frame.band_y * s);
        if !crate::look::widgets::dialog_banded(p) {
            let content = Rect::new(r.x, r.y, r.width, ch.frame.band_y - r.y);
            c.fill_rect(content.scaled(s), p.cs.window);
        }
        c.with_clip(ch.frame.content.scaled(s), |c| {
            let shell = item::pane(&band, self.focus == Focus::Shell);
            shellview::draw(c, text, &shell, &self.shell, &lay.shell, None, px);
        });
        if let (Some(bl), Some(tl)) = (&ch.pane, &ch.tree) {
            explorerbar::draw(c, text, &band, &pane_bar(bl.body.width), bl, px);
            let tree = &self.chrome.tree;
            let pane = item::pane(&band, self.focus == Focus::NavPane);
            treeview::draw(c, text, &pane, tree, tl, tree.bars.lit(), px);
        }
        let menu = self.context.as_ref().and_then(|c| c.menu);
        let mut bar = self.chrome.bar.clone();
        bar.pressed = match menu {
            Some(Menu::Organize) => Some(commandbar::Hit::Item(0)),
            Some(Menu::Views) => Some(commandbar::Hit::ViewsDrop),
            Some(Menu::More) => Some(commandbar::Hit::More),
            _ => bar.pressed,
        };
        if self.focus != Focus::Commands {
            bar.focus = None;
        }
        commandbar::draw(c, text, &band, &bar, &ch.bar, px);
        let mut nav = self.chrome.nav.clone();
        nav.crumbs.open_menu = match menu {
            Some(Menu::Chevron(i)) => Some(Part::Chevron(i)),
            Some(Menu::Folded) => Some(Part::Overflow),
            _ => None,
        };
        nav.buttons.open = menu == Some(Menu::Recent);
        let focus = match self.focus {
            Focus::Address => Some(navrow::Focus::Address),
            Focus::Search => Some(navrow::Focus::Search),
            _ => None,
        };
        let field = nav.crumbs.editing().then_some(&nav.crumbs.edit);
        c.clear_rect(ch.frame.nav.scaled(s));
        let caret = Caret::new(true, c.caret_on());
        navrow::draw(c, text, p, &nav, &ch.nav, field, focus, caret, px, &cm);
    }

    /// The address's open list, over everything but the menus.
    pub(super) fn draw_chrome_lists(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        p: &Paint,
        ch: &Layout,
        px: u32,
    ) {
        let crumbs = &self.chrome.nav.crumbs;
        if !crumbs.editing() {
            return;
        }
        let cm = self.drawn.0.get();
        let al = crate::controls::addressbar::field_layout(&crumbs.edit, ch.nav.address, &cm);
        crate::controls::addressbar::draw_list(c, text, p, &crumbs.edit, &al, px);
    }

    /// The chrome's nodes under `parent`, and the one with the keyboard while a part has it.
    pub(super) fn chrome_access(
        &self,
        ch: &Layout,
        text: &TextRenderer,
        px: u32,
        tree: &mut crate::access::Tree,
        parent: accesskit::NodeId,
    ) -> Option<accesskit::NodeId> {
        let cm = self.drawn.0.get();
        let nav = &self.chrome.nav;
        let field = nav.crumbs.editing().then_some(&nav.crumbs.edit);
        let nodes = navrow::access(nav, &ch.nav, field, text, px, &cm, tree, parent);
        let bar = commandbar::access(&self.chrome.bar, &ch.bar, tree, parent, "commands");
        let pane = ch.tree.map(|tl| {
            let name = tr!("filedlg-navigation");
            treeview::access(
                &self.chrome.tree,
                &tl,
                text,
                px,
                tree,
                parent,
                "navpane",
                &name,
            )
        });
        match self.focus {
            Focus::Address => Some(nodes.address),
            Focus::Search => Some(nodes.search),
            Focus::Commands => commandbar::focused_node(&self.chrome.bar, bar).or(Some(bar)),
            Focus::NavPane => pane,
            _ => None,
        }
    }
}

use crate::access::accesskit;

fn mode_glyph(mode: Mode) -> CmdGlyph {
    match mode {
        Mode::LargeThumbnails => CmdGlyph::LargeThumbnails,
        Mode::Thumbnails => CmdGlyph::Thumbnails,
        Mode::Tiles => CmdGlyph::Tiles,
        Mode::Icons => CmdGlyph::Icons,
        Mode::List => CmdGlyph::List,
        Mode::Details => CmdGlyph::Details,
    }
}

/// The view the Views icon steps to from `m`.
fn next_mode(m: Mode) -> Mode {
    match m {
        Mode::LargeThumbnails => Mode::Thumbnails,
        Mode::Thumbnails => Mode::Tiles,
        Mode::Tiles => Mode::Icons,
        Mode::Icons => Mode::List,
        Mode::List => Mode::Details,
        Mode::Details => Mode::LargeThumbnails,
    }
}
