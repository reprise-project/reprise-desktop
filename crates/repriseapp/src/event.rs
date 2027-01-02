use crate::{Actions, DragAction, Dropped, FileClip, Offered, heads};
use reprisekit::controls::hotkey;
use reprisekit::textedit::EditKey;
use std::path::PathBuf;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyInput {
    /// X keysym (`reprisekit::textedit::keysym`); 0 for an input method's commit or delete.
    pub sym: u32,
    pub utf8: Option<String>,
    pub mods: Mods,
    pub edit: Option<EditKey>,
}

impl KeyInput {
    /// A key as the seat sends it, with the editing command it stands for.
    pub fn pressed(sym: u32, utf8: Option<&str>, mods: Mods) -> Self {
        let edit = reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, utf8);
        KeyInput { sym, utf8: utf8.map(str::to_string), mods, edit }
    }

    /// A test's press of `sym`, a character's own number or a keysym from 0xfd00 on, which types
    /// nothing. Nor does a character under Ctrl.
    #[doc(hidden)]
    pub fn for_tests(sym: u32, mods: Mods) -> Self {
        let types = !mods.ctrl && !(0xfd00..=0xffff).contains(&sym);
        let typed = char::from_u32(sym).filter(|c| types && !c.is_control());
        KeyInput::pressed(sym, typed.map(String::from).as_deref(), mods)
    }

    /// An edit with no key of its own: an input method's, composed text or a screen reader's.
    pub fn keyless(edit: EditKey) -> Self {
        let utf8 = match &edit {
            EditKey::Insert(s) => Some(s.clone()),
            _ => None,
        };
        KeyInput { sym: 0, utf8, mods: Mods::default(), edit: Some(edit) }
    }

    /// Enter or keypad Enter, whatever is held with it.
    pub fn is_enter(&self) -> bool {
        use reprisekit::textedit::keysym;
        matches!(self.sym, keysym::RETURN | keysym::KP_ENTER)
    }

    pub fn is_delete(&self) -> bool {
        reprisekit::textedit::keysym::is_delete(self.sym, self.mods.ctrl, self.mods.alt)
    }
}

/// The keysym of the key that is down, for a window where a held one acts once.
#[derive(Default)]
pub struct HeldKey(Option<u32>);

impl HeldKey {
    /// The key that `ev` repeats: it was not let go. Takes every event of the window.
    pub fn repeated<'a>(&mut self, ev: &'a Event) -> Option<&'a KeyInput> {
        match ev {
            Event::Key(k) => return (self.0.replace(k.sym) == Some(k.sym)).then_some(k),
            Event::KeyUp(k) if self.0 == Some(k.sym) => self.0 = None,
            Event::Focus(false) => self.0 = None,
            _ => {}
        }
        None
    }
}

/// The text may be a password's character.
impl Drop for KeyInput {
    fn drop(&mut self) {
        self.utf8.zeroize();
        if let Some(EditKey::Insert(s)) = &mut self.edit {
            s.zeroize();
        }
    }
}

/// May be a password, so it is wiped on drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastedText(Zeroizing<String>);

impl std::ops::Deref for PastedText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for PastedText {
    fn from(text: String) -> PastedText {
        PastedText(Zeroizing::new(text))
    }
}

impl From<&str> for PastedText {
    fn from(text: &str) -> PastedText {
        text.to_string().into()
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

impl Mods {
    pub const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
    pub const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };
    pub const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };
}

/// `Mods` does not carry Super, so `logo` is up.
impl From<Mods> for hotkey::Mods {
    fn from(m: Mods) -> hotkey::Mods {
        hotkey::Mods { logo: false, ctrl: m.ctrl, alt: m.alt, shift: m.shift }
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

    /// The last position when it lies in px `(x, y)`, else the px's top-left, as for a synthetic
    /// event.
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
    /// `button` is the evdev code (0x110 left).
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
    /// A mouse wheel's turn in 120ths of a notch (positive is right and down), sent before the
    /// `ScrollAcross` and `Scroll` it makes; a touchpad sends none.
    Wheel {
        x: i32,
        y: i32,
        v120: (i32, i32),
        /// The columns and rows of the `ScrollAcross` and `Scroll` that follow; 0 sends none.
        lines: (i32, i32),
        mods: Mods,
    },
    /// In rows (positive is down), `reprisekit::pointer::WHEEL_ROWS` per wheel notch.
    Scroll {
        x: i32,
        y: i32,
        rows: i32,
    },
    /// In columns (positive is right). A diagonal frame sends this first, then `Scroll`.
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
    /// A menu bar activates on Alt's release, not on the key after it.
    KeyUp(KeyInput),
    Pointer(PointerInput),
    /// A screen reader's focus for the control at this point, where
    /// [`Extended::reader`](crate::Extended::reader) moved none: a box has no form that it could.
    ReaderFocus(i32, i32),
    Resized,
    /// The logical size of the output the main window is on, the last it entered; sent when that
    /// changes.
    Output((i32, i32)),
    /// The caret's blink flipped (`ctx.caret_on`). It goes to the window with the keyboard, else
    /// the one under the pointer, and only while that window's last frame drew a focused field's
    /// caret or a form of it waits to show a label tip. The answer's redraw draws the caret and the
    /// tip alone, so nothing else may change during it.
    Blink,
    Tick,
    Pasted(PastedText),
    /// Asked for with `Reply::paste_primary`.
    PastedPrimary(PastedText),
    /// With the id of the read when the files are a cut.
    PastedFiles(FileClip, Option<crate::CutId>),
    /// The clipboard's picture in the file format it was offered in, asked for with
    /// `Reply::paste_image`; empty when the clipboard holds no picture.
    PastedImage(Vec<u8>),
    Focus(bool),
    /// Sent just before the press that gave the window the keyboard: its last `Focus(true)` came
    /// with a click on it ([`crate::keys::armed`]).
    FocusClick,
    /// Sent just after a `Focus(true)`: the clipboard history or the emoji panel had the keyboard
    /// and gave it back ([`crate::keys::armed`]).
    FocusKept,
    /// The window menu, a key or a window rule put the main window on top or took it off, for a
    /// program whose [`Extended::on_top`](crate::Extended::on_top) is `Some`.
    OnTop(bool),
    /// Nothing of the window shows (minimized, on another desktop, under the lock or with every
    /// screen off), or it shows again.
    Suspended(bool),
    /// Sent on each change of the main window, also one the program did not ask for with
    /// [`Reply::fullscreen`](crate::Reply::fullscreen).
    Fullscreen(bool),
    /// The user took the compositor's shortcuts back
    /// ([`Extended::shortcuts_inhibited`](crate::Extended::shortcuts_inhibited)) with
    /// Super+Shift+Escape. The modifiers held for that chord are not a hot-key field's to record.
    ShortcutsInactive,
    /// On `MAIN` the program answers `Reply::quit`; on a child it drops that `Child`; a flyout is
    /// gone, so the program stops returning it. A window under a modal child gets none while the
    /// child is up. A child also gets one when the window it sits over (`Extended::parent`) closes.
    CloseRequest,
    /// From `Waker::wake`. Delivered on `MAIN` even when the main window is hidden, so `win` means
    /// nothing.
    Wake,
    /// A drag came over this window. The program answers this and every `DragMotion` with
    /// [`Reply::drag_accept`](crate::Reply::drag_accept); without an answer the last one stands,
    /// and a new drag starts refused. `source` is what the dragging program allows, `action` what a
    /// drop would do now (None before the first answer). `own` is this program's running drag.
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
    /// Another program's files, read ahead of the drop and sent once after `DragEnter`, so the
    /// program can pick move or copy, or refuse a folder dropped into itself. Empty for web
    /// addresses.
    DragFiles {
        paths: Vec<PathBuf>,
    },
    /// The drag left, or `landed` names a drop whose data does not come.
    DragLeave {
        landed: Option<DropId>,
    },
    /// The drop ends the drag as `DragLeave` would; its data follows in the `DragDrop` with the
    /// same `drop`, or a `DragLeave` naming it. The data can take minutes and the next drag can
    /// come first, so a program picks the drop's target now and keeps it under `drop`.
    DragLanded {
        x: i32,
        y: i32,
        drop: DropId,
    },
    /// With `DragAction::Ask` the program asks the user, then answers with
    /// [`Reply::answer_drop`](crate::Reply::answer_drop), now or later, picking among `source` (a
    /// drop menu greys the rest); any other action is already settled.
    DragDrop {
        x: i32,
        y: i32,
        data: Dropped,
        action: DragAction,
        source: Actions,
        drop: DropId,
    },
    /// `Changed` with the id of the `Extended::drop_form` field that a drop changed. A file
    /// dialog's is `fielddrop::FILE_NAME`, also after a paste that moved its Files of type.
    FieldDropped(reprisekit::controls::form::Event),
    /// The `Ask` drop this window was answering is gone, or the answer was an action the source
    /// does not allow. Nothing was finished.
    DropCancelled,
    /// The drag of [`Reply::start_drag`](crate::Reply::start_drag) is over. `dropped`: a target
    /// took it. `action`: what the target said it did, None when it never said (refusal, cancel, or
    /// a target that drops the offer unfinished, as some GTK programs do). The target does a move
    /// itself; the source deletes nothing.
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
    /// `MAIN`; tokenless without xdg-activation or a seat, while the program quits, or after 35 s.
    Handoff(reprisebus::instance::Handoff),
    /// The newest trial
    /// ([`HeadRequests::configure_on_trial`](crate::heads::HeadRequests::configure_on_trial)) is
    /// over, on `MAIN`. A refused trial is not told: its configuration fails.
    TrialEnded(heads::TrialEnd),
    /// A [`Reply::spawn`](crate::Reply::spawn) did not start, on the window whose reply asked for
    /// it (`MAIN` once it has closed): the error box's title and text.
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
        let key = |sym, ctrl, shift, alt| KeyInput::for_tests(sym, Mods { ctrl, shift, alt });
        for sym in [keysym::DELETE, keysym::KP_DELETE] {
            assert!(key(sym, false, false, false).is_delete());
            assert!(key(sym, false, true, false).is_delete(), "Shift+Delete");
            for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
                for shift in [false, true] {
                    assert!(!key(sym, ctrl, shift, alt).is_delete(), "{ctrl} {shift} {alt}");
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
