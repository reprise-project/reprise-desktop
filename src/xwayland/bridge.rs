//! The clipboard bridge's rules: docs/security.md, "X11 programs". Each event is ruled from the
//! focus and the X11 owner at that moment.

use smithay::wayland::selection::SelectionTarget;

/// An X11 selection event the seat rules on. An X11 owner change rules nothing until the new
/// owner lists its targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The selection's X11 owner listed its targets.
    Targets,
    /// The selection's X11 owner let go of it.
    Cleared,
    /// An X11 client asks to read the seat's selection.
    Read,
}

/// The focused window, as the rules see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Focus {
    None,
    Locked,
    X11,
    /// A Wayland window, with the app id of the Flatpak security context its client came in on.
    Wayland(Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The X11 copy becomes the seat's, or the X11 client reads the seat's.
    Allow,
    /// [`Verdict::Allow`] without the focus: the new copy keeps the sandbox mark of the one it
    /// replaces.
    Renew,
    /// The seat takes nothing from X11 and gives it nothing. An X11 copy it holds when
    /// [`Event::Targets`] is refused is no longer X11's to read: the host ends it.
    Refuse,
    /// The seat's selection, which an X11 client holds, is emptied.
    Clear,
}

/// The rule for every X11 client: it takes and reads while an X11 window has the focus, and an
/// owner letting go empties an X11 client's copy on the seat whatever has the focus.
fn base_verdict(event: Event, focus: &Focus, x11_holds: bool) -> Verdict {
    match event {
        Event::Cleared if x11_holds => Verdict::Clear,
        Event::Targets | Event::Read if *focus == Focus::X11 => Verdict::Allow,
        _ => Verdict::Refuse,
    }
}

/// [`base_verdict`], but a clipboard take is allowed while a Wayland window of `owner_app`'s
/// Flatpak app is focused, and to the client whose copy it `renews` while the desktop is unlocked.
pub fn verdict(
    event: Event,
    selection: SelectionTarget,
    focus: &Focus,
    x11_holds: bool,
    renews: bool,
    owner_app: impl FnOnce() -> Option<String>,
) -> Verdict {
    let base = base_verdict(event, focus, x11_holds);
    let take = event == Event::Targets && selection == SelectionTarget::Clipboard;
    if base != Verdict::Refuse || !take {
        return base;
    }
    match focus {
        Focus::Wayland(Some(app)) if owner_app().as_ref() == Some(app) => Verdict::Allow,
        Focus::None | Focus::Wayland(_) if renews => Verdict::Renew,
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "org.example.Pass";
    const OTHER: &str = "org.example.Other";

    /// An X11 selection owner, as the X server and `/proc` would show it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Owner {
        Host,
        Sandboxed(&'static str),
        /// A `/.flatpak-info` naming [`PASS`] in a host scope.
        Claims,
        /// A pid no process holds.
        Gone,
        /// Xwm's selection window, or nobody: no pid. The root and Xwm's other windows read as
        /// this or as [`Owner::Host`].
        Unnamed,
    }

    /// The `(pid, proc)` the owner's window creator reads back as.
    struct Procs {
        host: std::path::PathBuf,
        pass: std::path::PathBuf,
        other: std::path::PathBuf,
        claims: std::path::PathBuf,
    }

    impl Procs {
        fn new() -> Procs {
            let scope = |app: &str| {
                let info = format!("[Application]\nname={app}\n");
                crate::sandbox::test_proc(&format!("app-flatpak-{app}-7.scope"), Some(&info))
            };
            let pass_info = format!("[Application]\nname={PASS}\n");
            Procs {
                host: crate::sandbox::test_proc("app-reprise-foot-1.scope", None),
                pass: scope(PASS),
                other: scope(OTHER),
                claims: crate::sandbox::test_proc("app-foot-2.scope", Some(&pass_info)),
            }
        }

        fn app(&self, owner: Owner) -> Option<String> {
            let me = std::process::id();
            let (pid, proc) = match owner {
                Owner::Host => (me, &self.host),
                Owner::Sandboxed(PASS) => (me, &self.pass),
                Owner::Sandboxed(_) => (me, &self.other),
                Owner::Claims => (me, &self.claims),
                Owner::Gone => (u32::MAX, &self.pass),
                Owner::Unnamed => return None,
            };
            crate::sandbox::x11_owner_app(pid, proc)
        }
    }

    #[test]
    fn every_event_is_ruled_from_the_focus_the_owner_and_the_holder() {
        let focuses = [
            Focus::None,
            Focus::Locked,
            Focus::X11,
            Focus::Wayland(None),
            Focus::Wayland(Some(PASS.into())),
            Focus::Wayland(Some(OTHER.into())),
        ];
        let procs = Procs::new();
        let owners = [
            Owner::Host,
            Owner::Sandboxed(PASS),
            Owner::Sandboxed(OTHER),
            Owner::Claims,
            Owner::Gone,
            Owner::Unnamed,
        ]
        .map(|o| (o, procs.app(o)));
        let rule = |event, selection, focus: &Focus, held, (owner, app): &(Owner, _)| {
            let (x11_holds, renews) = held;
            let clipboard = selection == SelectionTarget::Clipboard;
            let want = match (event, focus) {
                (Event::Cleared, _) if x11_holds => Verdict::Clear,
                (Event::Targets | Event::Read, Focus::X11) => Verdict::Allow,
                (Event::Targets, Focus::Wayland(Some(f)))
                    if clipboard && matches!(owner, Owner::Sandboxed(o) if o == f) =>
                {
                    Verdict::Allow
                }
                (Event::Targets, Focus::None | Focus::Wayland(_)) if clipboard && renews => {
                    Verdict::Renew
                }
                _ => Verdict::Refuse,
            };
            let read = std::cell::Cell::new(false);
            let got = verdict(event, selection, focus, x11_holds, renews, || {
                read.set(true);
                Option::clone(app)
            });
            let at = format!("{event:?} {selection:?} {focus:?} {owner:?} holds, renews {held:?}");
            assert_eq!(got, want, "{at}");
            let takes = event == Event::Targets && clipboard;
            let reads = takes && matches!(focus, Focus::Wayland(Some(_)));
            assert_eq!(read.get(), reads, "{at}: the owner is read only for a take");
        };
        for event in [Event::Targets, Event::Cleared, Event::Read] {
            for selection in [SelectionTarget::Clipboard, SelectionTarget::Primary] {
                for focus in &focuses {
                    for owner in &owners {
                        for held in [(false, false), (true, false), (true, true)] {
                            rule(event, selection, focus, held, owner);
                        }
                    }
                }
            }
        }
    }
}
