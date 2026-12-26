//! Turning the computer off or restarting it from the login screen while others are logged on,
//! which an administrator's password allows.

use std::time::Instant;

use reprise_accounts_helper::switch::ADMIN_GROUPS;
use repriselogin::greeter::{ErrorKind, GreeterReply, PowerAction};

use super::{
    Conversation, Daemon, Effect, LookUpKey, Looked, Phase, Purpose, REFUSE_DELAY, Timer, WorkerId,
};
use crate::worker::AUTH_FAILED;

const EXPIRED: &str = "the password has expired";

impl Daemon {
    pub(super) fn admin_authenticated(
        &mut self,
        now: Instant,
        worker: WorkerId,
        user: String,
        uid: u32,
        expired: bool,
        out: &mut Vec<Effect>,
    ) {
        if uid == 0 {
            log::warn!(
                "root was refused as the administrator to turn the computer off or restart it"
            );
            return self.refuse_admin(now, worker, out);
        }
        // Before the look-up, so it never tells who is an administrator.
        if expired {
            return self.fail_conversation(ErrorKind::Expired, EXPIRED.into(), out);
        }
        let c = self.conversation.as_mut().expect("conversation");
        c.user = user.clone();
        c.phase = Phase::Admin { worker, uid };
        out.push(Effect::LookUp {
            key: LookUpKey::Admin(worker),
            user,
            groups: ADMIN_GROUPS.map(String::from).into(),
        });
    }

    /// Anyone but a member with PAM's uid hears a wrong password's words, so the reply never tells
    /// who is an administrator.
    pub(super) fn admin_member(
        &mut self,
        now: Instant,
        worker: WorkerId,
        found: Looked,
        out: &mut Vec<Effect>,
    ) {
        let Some(Conversation {
            phase: Phase::Admin { worker: w, uid: pam_uid },
            purpose: Purpose::Power(action),
            ref user,
            ..
        }) = self.conversation
        else {
            return;
        };
        if w != worker {
            return;
        }
        if found != (Looked::Account { uid: pam_uid, member: true }) {
            match found {
                Looked::Failed => {
                    log::warn!("{user}'s group look-up failed; the computer stays on")
                }
                _ => log::info!("{user} is not an administrator; the computer stays on"),
            }
            return self.refuse_admin(now, worker, out);
        }
        let c = self.conversation.take().expect("conversation");
        if let Some(w) = c.worker {
            out.push(Effect::Kill(w));
        }
        let what = match action {
            PowerAction::PowerOff => "turns the computer off",
            PowerAction::Reboot => "restarts the computer",
        };
        log::info!("{} {what} as an administrator", c.user);
        if self.greeter_runs(c.greeter) {
            out.push(Effect::Reply(GreeterReply::Success));
        }
        out.push(Effect::Power(action));
    }

    /// After `REFUSE_DELAY`, so a refused right password takes as long as a wrong one. The
    /// worker is killed now.
    pub(super) fn refuse_admin(&mut self, now: Instant, worker: WorkerId, out: &mut Vec<Effect>) {
        let c = self.conversation.as_mut().expect("conversation");
        if let Some(w) = c.worker.take() {
            out.push(Effect::Kill(w));
        }
        c.phase = Phase::Refusing { worker };
        let waited = now.saturating_duration_since(c.heard);
        if waited < REFUSE_DELAY {
            return out.push(Effect::Arm {
                timer: Timer::AdminRefuse(worker),
                after: REFUSE_DELAY - waited,
            });
        }
        log::debug!(
            "an administrator check was slow: {waited:?}, past the \
                 {REFUSE_DELAY:?} a refusal waits"
        );
        self.fail_conversation(ErrorKind::Auth, AUTH_FAILED.into(), out);
    }

    /// A refusal cancelled since finds no conversation.
    pub(super) fn admin_refuse_over(
        &mut self,
        now: Instant,
        worker: WorkerId,
        out: &mut Vec<Effect>,
    ) {
        let Some(Conversation { phase: Phase::Refusing { worker: w }, heard, .. }) =
            self.conversation
        else {
            return;
        };
        if w != worker {
            return;
        }
        let left = REFUSE_DELAY.saturating_sub(now.saturating_duration_since(heard));
        if !left.is_zero() {
            return out.push(Effect::Arm { timer: Timer::AdminRefuse(worker), after: left });
        }
        self.fail_conversation(ErrorKind::Auth, AUTH_FAILED.into(), out);
    }
}
