//! A session moving between the console and remote clients: the background mark, the
//! interface and outputs the login screen remembers, and a session left without its login worker.

use std::time::Instant;

use log::Level;
use repriselogin::Interface;
use repriselogin::machine::ShownOutput;

use super::{Daemon, Effect, EndReason, World};

impl Daemon {
    /// Keeps session `id`'s interface on its entry; only seat0's active session's is remembered.
    pub(super) fn hello(
        &mut self,
        id: &str,
        interface: Interface,
        seat_active: Option<&str>,
        out: &mut Vec<Effect>,
    ) {
        self.sessions.set_interface(id, interface);
        if seat_active == Some(id) {
            self.remember_interface(interface, out);
        }
    }

    /// Keeps session `id`'s outputs on its entry, at scale 1 where the scale is too large for the
    /// login screen. Only the console session's are remembered: seat0's active one, on the VT the
    /// console shows as the report is handled. A layout the login screen could not take is
    /// skipped; the session's link logged it.
    pub(super) fn shown_outputs(
        &mut self,
        world: &World,
        id: &str,
        mut outputs: Vec<ShownOutput>,
        seat_active: Option<&str>,
        out: &mut Vec<Effect>,
    ) {
        if !ShownOutput::layout_ok(&outputs) {
            return;
        }
        ShownOutput::floor(&mut outputs);
        let shown = (self.sessions.by_id(id)).is_some_and(|e| e.vt == world.active_vt);
        if seat_active == Some(id) && shown {
            self.remember_outputs(&outputs, out);
        }
        self.sessions.set_outputs(id, outputs);
    }

    /// The session on `vt` is the console's from now on, and its interface and outputs are
    /// remembered.
    pub(super) fn console_on_vt(&mut self, vt: u16, out: &mut Vec<Effect>) {
        let Some(e) = self.sessions.iter().find(|e| e.vt == vt) else {
            return;
        };
        let (id, interface, outputs) = (e.id.clone(), e.interface, e.outputs.clone());
        if e.background {
            out.push(Effect::Log(
                Level::Info,
                format!("{}'s background session {id} is on the console", e.user),
            ));
            self.bring_to_console(&id);
        }
        if let Some(interface) = interface {
            self.remember_interface(interface, out);
        }
        self.remember_outputs(&outputs, out);
    }

    /// Session `id` is the console's: not background, and no disconnect time can end it.
    pub(super) fn bring_to_console(&mut self, id: &str) {
        self.sessions.set_background(id, false);
        self.cancel_unviewed_end(id);
    }

    /// A hand-over to `uid`'s session while the console shows another VT marks it a background
    /// session, armed to end like one until a client shows; an unknown `active_vt` (0) marks none.
    pub(super) fn reached_remotely(
        &mut self,
        now: Instant,
        world: &World,
        uid: u32,
        out: &mut Vec<Effect>,
    ) {
        let Some(e) = self.sessions.by_uid(uid) else {
            return;
        };
        if e.background || world.active_vt == 0 || world.active_vt == e.vt {
            return;
        }
        out.push(Effect::Log(
            Level::Info,
            format!(
                "{}'s session {} is in the background with a remote client",
                e.user, e.id
            ),
        ));
        let id = e.id.clone();
        self.sessions.set_background(&id, true);
        if !self.remote.viewers.contains_key(&uid) {
            self.arm_disconnected(now, id, out);
        }
    }

    /// Ends session `id` when its entry is `uid`'s: without its worker it has no PAM handle
    /// to close. The `SessionRemoved` that follows drops its entry.
    pub(super) fn session_orphaned(&mut self, id: &str, uid: u32, out: &mut Vec<Effect>) {
        let Some(e) = self.sessions.by_id(id).filter(|e| e.uid == uid) else {
            return;
        };
        out.push(Effect::Log(
            Level::Warn,
            format!("{}'s session {id} lost its login worker; ending it", e.user),
        ));
        self.ending(id, EndReason::Orphaned);
        out.push(Effect::TerminateSession(id.into()));
    }

    fn remember_interface(&mut self, interface: Interface, out: &mut Vec<Effect>) {
        if self.remembered.last_interface != Some(interface) {
            self.remembered.last_interface = Some(interface);
            out.push(Effect::Remember(self.remembered.clone()));
        }
    }

    fn remember_outputs(&mut self, outputs: &[ShownOutput], out: &mut Vec<Effect>) {
        if !outputs.is_empty() && self.remembered.last_outputs != outputs {
            self.remembered.last_outputs = outputs.to_vec();
            out.push(Effect::Remember(self.remembered.clone()));
        }
    }
}
