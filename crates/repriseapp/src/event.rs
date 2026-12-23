use crate::{Actions, DragAction, Dropped, FileClip, Offered, heads};
use reprisekit::controls::hotkey;
use reprisekit::textedit::EditKey;
use std::path::PathBuf;
use zeroize::Zeroize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    /// The X keysym (see `reprisekit::textedit::keysym`); 0 (NoSymbol)
    /// for an input method's commit (its text in `utf8` too) or delete.
    pub sym: u32,
    pub utf8: Option<String>,
    pub mods: Mods,
    pub edit: Option<EditKey>,
}

impl KeyInput {
    /// Delete or keypad Delete with neither Ctrl nor Alt held (Shift may be): the key a program
    /// deletes, ends or cancels its selection on.
    pub fn is_delete(&self) -> bool {
        use reprisekit::textedit::keysym;
        matches!(self.sym, keysym::DELETE | keysym::KP_DELETE) && !self.mods.ctrl && !self.mods.alt
    }
}

/// A key may be a password's character, so its text is zeroized once the
/// program is done with it.
impl Drop for KeyInput {
    fn drop(&mut self) {
        self.utf8.zeroize();
        if let Some(EditKey::Insert(s)) = &mut self.edit {
            s.zeroize();
        }
    }
}

pub const BTN_LEFT: u32 = 0x110;

pub const BTN_RIGHT: u32 = 0x111;

pub const BTN_MIDDLE: u32 = 0x112;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// The kit's modifiers for these; `Mods` does not carry Super, so `logo` is up.
impl From<Mods> for hotkey::Mods {
    fn from(m: Mods) -> hotkey::Mods {
        hotkey::Mods {
            logo: false,
            ctrl: m.ctrl,
            alt: m.alt,
            shift: m.shift,
        }
    }
}

/// The last position the host gave [`Extended::pointer_at`](crate::Extended::pointer_at), for a
/// program that places the pointer finer than a logical px (on a layer at a fractional scale).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FinePoint(Option<(f64, f64)>);

impl FinePoint {
    pub fn set(&mut self, at: (f64, f64)) {
        self.0 = Some(at);
    }

    /// A [`PointerInput`]'s `(x, y)` to the fraction of a px: the last position when it lies in
    /// that px (an event carries it truncated), else the px's top-left, as for a synthetic event.
    pub fn at(&self, x: i32, y: i32) -> (f64, f64) {
        match self.0 {
            Some((fx, fy)) if (fx as i32, fy as i32) == (x, y) => (fx, fy),
            _ => (f64::from(x), f64::from(y)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerInput {
    Motion {
        x: i32,
        y: i32,
    },
    /// `button` is the evdev code (0x110 left, 0x111 right, 0x112 middle).
    Press {
        x: i32,
        y: i32,
        button: u32,
        time: u32,
        mods: Mods,
    },
    Release {
        x: i32,
        y: i32,
        button: u32,
        mods: Mods,
    },
    /// A mouse wheel's turn in 120ths of a notch (horizontal, vertical; positive is right and
    /// down), sent before the `ScrollAcross` and `Scroll` it makes; a touchpad sends none. A
    /// hot-key field records a turn from it.
    Wheel {
        x: i32,
        y: i32,
        v120: (i32, i32),
        /// The columns and rows of the `ScrollAcross` and `Scroll` that follow; 0 sends none.
        lines: (i32, i32),
        mods: Mods,
    },
    /// Vertical scroll in rows (positive is down), `reprisekit::pointer::WHEEL_ROWS`
    /// per wheel notch.
    Scroll {
        x: i32,
        y: i32,
        rows: i32,
    },
    /// Horizontal scroll in columns (positive is right), counted as `Scroll` counts rows. A
    /// diagonal frame sends this first, then `Scroll`.
    ScrollAcross {
        x: i32,
        y: i32,
        cols: i32,
    },
    Leave,
}

impl PointerInput {
    pub fn position(&self) -> Option<(i32, i32)> {
        match *self {
            PointerInput::Motion { x, y }
            | PointerInput::Press { x, y, .. }
            | PointerInput::Release { x, y, .. }
            | PointerInput::Wheel { x, y, .. }
            | PointerInput::Scroll { x, y, .. }
            | PointerInput::ScrollAcross { x, y, .. } => Some((x, y)),
            PointerInput::Leave => None,
        }
    }
}

/// One drop on a window, from its `DragLanded` to its `DragDrop` or `DragLeave`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DropId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Key(KeyInput),
    /// A key pressed with Super held that the compositor passed on. It is never text, an access
    /// key or a program's key binding: only a focused hot-key field records it.
    SuperKey(KeyInput),
    /// A key came back up. A menu bar activates on Alt's release,
    /// not on the key after it.
    KeyUp(KeyInput),
    Pointer(PointerInput),
    Resized,
    /// The main window is on an output this big, in logical px: sent
    /// each time it enters one (with several, the last it entered).
    Output((i32, i32)),
    /// The caret's blink flipped (`ctx.caret_on`). It goes to the window
    /// with the keyboard, else the one under the pointer, else nowhere, and
    /// only while that window's last frame drew a focused field's caret or one
    /// of its forms waits to show a label tip. The answer's redraw draws the
    /// caret and the tip alone, so nothing else may change during it.
    Blink,
    Tick,
    Pasted(String),
    /// The primary selection's text, asked for with `Reply::paste_primary`.
    PastedPrimary(String),
    /// The clipboard's files, with the id of the read when they are a cut.
    PastedFiles(FileClip, Option<crate::CutId>),
    /// The clipboard's picture in the file format it was offered in, asked for with
    /// `Reply::paste_image`; empty when the clipboard holds no picture.
    PastedImage(Vec<u8>),
    Focus(bool),
    /// Sent just before the press that gave the window the keyboard: its last `Focus(true)` came
    /// with a click on it, not from the window taking the keyboard on its own
    /// ([`crate::keys::armed`]).
    FocusClick,
    /// The window menu, a key or a window rule put the main window on top or took it off, for a
    /// program whose [`Extended::on_top`](crate::Extended::on_top) is `Some`.
    OnTop(bool),
    /// The compositor suspended the window (minimized, on another desktop or under the lock:
    /// nothing of it shows) or shows it again; sent on each change.
    Suspended(bool),
    /// The main window went full screen or came out of it; sent on each change, whether the program
    /// asked with [`Reply::fullscreen`](crate::Reply::fullscreen), the user dragged it out or its
    /// tab was hidden or shown.
    Fullscreen(bool),
    /// The compositor took its shortcuts back from the window that held
    /// them ([`Extended::shortcuts_inhibited`](crate::Extended::shortcuts_inhibited)), on the user's
    /// Super+Shift+Escape. The modifiers held for that chord are no
    /// longer a hot-key field's to record.
    ShortcutsInactive,
    /// The frame's X, or the window menu's Close. On `MAIN` the program
    /// answers `Reply::quit`; on a child it drops that `Child`. On a
    /// flyout, the compositor took it away; the program stops returning
    /// it from `Extended::flyout`. A window under a modal child gets none
    /// while the child is up. A child gets one from the host when the
    /// window it sits over (`Extended::parent`) closes and it stays.
    CloseRequest,
    /// Something off the event loop's thread has work for the program (see
    /// `Waker::wake`). Delivered on `MAIN` even when the main window is
    /// hidden, so `win` means nothing.
    Wake,
    /// A drag from any program came over this window, at `(x, y)`. The program answers this and
    /// every `DragMotion` with [`Reply::drag_accept`](crate::Reply::drag_accept); without an answer
    /// the last one stands, and a new drag starts refused. `source` is what the dragging program
    /// allows; `action` is what a drop would do as the compositor has it now (None before the first
    /// answer). `own` is a drag this program started and has not dropped yet, whose files it knows
    /// already.
    DragEnter {
        x: i32,
        y: i32,
        offered: Offered,
        source: Actions,
        action: Option<DragAction>,
        own: bool,
    },
    DragMotion {
        x: i32,
        y: i32,
        action: Option<DragAction>,
    },
    /// The files of another program's drag, read ahead of the drop and sent
    /// once after `DragEnter` (an `own` drag's are known), so the program can
    /// pick move or copy, or refuse a folder dropped into itself. Empty for
    /// web addresses.
    DragFiles {
        paths: Vec<PathBuf>,
    },
    /// The drag left, or `landed` names a drop whose data does not come.
    DragLeave {
        landed: Option<DropId>,
    },
    /// The drag was dropped here at `(x, y)`; its data follows in the `DragDrop` with the same
    /// `drop`, or a `DragLeave` naming it. This ends the drag the way `DragLeave` would. The data
    /// can take minutes and the next drag can come first, so a program picks the drop's target
    /// now and keeps it under `drop`.
    DragLanded {
        x: i32,
        y: i32,
        drop: DropId,
    },
    /// The data of drop `drop`, which landed here at `(x, y)`.
    /// With `DragAction::Ask` the program asks the user, then answers
    /// with [`Reply::answer_drop`](crate::Reply::answer_drop) (now or later), picking among
    /// `source`, what the dragging program allows (a drop menu greys the
    /// rest); any other action is already settled when this arrives.
    DragDrop {
        x: i32,
        y: i32,
        data: Dropped,
        action: DragAction,
        source: Actions,
        drop: DropId,
    },
    /// A drag dropped on a field of the window's `Extended::drop_form` changed it (`Changed`
    /// with the field's id), as a key or paste in it would; `Extended::drop_file_dialog`'s File
    /// name reports `fielddrop::FILE_NAME`, also after a paste or completion moved its Files of
    /// type, so the dialog's drive lists the folder again before it draws.
    FieldDropped(reprisekit::controls::form::Event),
    /// The `Ask` drop this window was answering is gone: the dragging
    /// program or the compositor dropped it, or the answer was an action
    /// the source does not allow. Nothing was finished.
    DropCancelled,
    /// The drag this window started with [`Reply::start_drag`](crate::Reply::start_drag) is over.
    /// `dropped`: released over a target that took it. `action`: what the
    /// target said it did, None when it never said (refusal, cancel, or a
    /// target that drops the offer unfinished, as some GTK programs do). The
    /// target does a move itself; the source deletes nothing.
    DragEnd {
        dropped: bool,
        action: Option<DragAction>,
    },
    /// The outputs as the compositor has them, on `MAIN`, after every change, for a program that
    /// asked ([`Extended::output_management`](crate::Extended::output_management)). Empty when the compositor
    /// offers no output management.
    Heads(Vec<heads::Head>),
    HeadsApplied {
        serial: u32,
        ok: bool,
    },
    /// One token [`Reply::handoffs`](crate::Reply::handoffs) asked for, in the order asked, on
    /// `MAIN`; tokenless without xdg-activation or a seat, while the program quits, or once the
    /// token has not come in 35 s.
    Handoff(reprisebus::instance::Handoff),
    /// The trial begun with the newest
    /// [`HeadRequests::configure_on_trial`](crate::heads::HeadRequests::configure_on_trial) is
    /// over, on `MAIN`; an older trial's end is not told. A refused trial is not told: its
    /// configuration fails.
    TrialEnded(heads::TrialEnd),
    /// A [`Reply::spawn`](crate::Reply::spawn) with a `spawn_dir` did not start, on the window
    /// whose reply asked for it (`MAIN` once it has closed): the error box's title and text.
    StartFailed {
        title: String,
        text: String,
    },
}

#[cfg(test)]
mod tests {
    use super::{FinePoint, KeyInput, Mods};
    use reprisekit::textedit::keysym;

    #[test]
    fn delete_is_a_delete_only_with_neither_ctrl_nor_alt_held() {
        let key = |sym, ctrl, shift, alt| KeyInput {
            sym,
            utf8: None,
            mods: Mods { ctrl, shift, alt },
            edit: None,
        };
        for sym in [keysym::DELETE, keysym::KP_DELETE] {
            assert!(key(sym, false, false, false).is_delete());
            assert!(key(sym, false, true, false).is_delete(), "Shift+Delete");
            for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
                for shift in [false, true] {
                    assert!(
                        !key(sym, ctrl, shift, alt).is_delete(),
                        "{ctrl} {shift} {alt}"
                    );
                }
            }
        }
        assert!(!key(keysym::BACKSPACE, false, false, false).is_delete());
    }

    #[test]
    fn a_fine_point_refines_only_the_px_it_lies_in() {
        let mut f = FinePoint::default();
        assert_eq!(f.at(3, 4), (3.0, 4.0), "nothing set: the px's top-left");
        f.set((3.75, 4.25));
        assert_eq!(f.at(3, 4), (3.75, 4.25));
        assert_eq!(f.at(5, 4), (5.0, 4.0), "another px: its top-left");
        f.set((-0.5, 2.5));
        assert_eq!(f.at(0, 2), (-0.5, 2.5), "an event truncates toward zero");
    }
}
