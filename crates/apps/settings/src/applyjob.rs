//! Apply's and Restore Defaults' writes under home (config.toml, the autostart entries, the proxy
//! file and locale.conf), run on [`SettingsApp::home`] in one job. The loop waits [`WRITE_WAIT`]
//! for it. The job and the loop agree on one commit point: the job reads what every part reads,
//! commits (inside config.toml's edit when it has one) and then writes every part;
//! the loop gives up only on a job that has not committed, which then writes nothing, and says
//! home does not answer. A job that committed and outlasts the wait is taken in when it lands,
//! before any later press; a close waits for it until the close wait, then shows the sheet with a
//! box, and a second close quits.

use crate::{SettingsApp, autostart, model};
use reprisefs::autostart::Entry;
use reprisefs::region::Choice;
use reprisekit::tr;
use reprisexdg::worker::Answer;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

/// How long a press waits for its writes under home before it says home does not answer.
pub(crate) const WRITE_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(3)
};

/// Rewrites config.toml's text.
pub(crate) type ConfigEdit = Box<dyn FnOnce(&str) -> Result<String, String> + Send>;

/// The writes one press sends.
#[derive(Default)]
pub(crate) struct Writes {
    pub(crate) config: Option<(PathBuf, ConfigEdit)>,
    pub(crate) autostart: Option<Autostart>,
    pub(crate) proxy: Option<(PathBuf, Vec<(&'static str, String)>)>,
    pub(crate) region: Option<(PathBuf, Choice)>,
}

/// The autostart entries whose check moved, each with its new check.
pub(crate) struct Autostart {
    pub(crate) dir: PathBuf,
    pub(crate) desktops: Vec<String>,
    pub(crate) config_dirs: Vec<PathBuf>,
    pub(crate) moved: Vec<(Entry, bool)>,
}

/// Why config.toml was left as it was.
pub(crate) enum Unwritten {
    /// It does not parse.
    Parse(String),
    /// The loop gave up on the job before it committed.
    GaveUp,
}

/// What a [`Writes`] job did; a part it never reached is None or missing.
#[derive(Default)]
pub(crate) struct Written {
    pub(crate) config: Option<std::io::Result<Result<String, Unwritten>>>,
    pub(crate) autostart: Vec<(String, std::io::Result<()>)>,
    pub(crate) proxy: Option<std::io::Result<()>>,
    pub(crate) region: Option<std::io::Result<()>>,
}

/// What the sheet takes in once a part is written.
#[derive(Default)]
pub(crate) struct Sent {
    /// The settings config.toml's write applies; None for Restore Defaults, whose written text
    /// the sheet reads back in.
    pub(crate) want: Option<model::Settings>,
    pub(crate) proxy: Option<(reprisefs::proxy::Proxy, Vec<(String, String)>)>,
    pub(crate) region: Option<Choice>,
}

/// A press's committed writes that outlasted their wait.
pub(crate) struct Late {
    seq: u64,
    sent: Sent,
    answer: Answer<Written>,
}

/// How a press's writes went.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pressed {
    /// They landed within the wait: whether all were written.
    Done(bool),
    /// They committed and are still going; they are taken in when they land.
    Landing,
    /// Home did not answer and nothing was written; the box says so.
    Unanswered,
}

const RUNNING: u8 = 0;
const COMMITTED: u8 = 1;
const GAVE_UP: u8 = 2;

/// Moves `turn` from [`RUNNING`] to `to`; false when the other side moved it first.
fn turn_to(turn: &AtomicU8, to: u8) -> bool {
    let moved = turn.compare_exchange(RUNNING, to, Ordering::AcqRel, Ordering::Acquire);
    moved.is_ok() || turn.load(Ordering::Acquire) == to
}

impl Writes {
    fn is_empty(&self) -> bool {
        self.config.is_none()
            && self.autostart.is_none()
            && self.proxy.is_none()
            && self.region.is_none()
    }

    /// Reads what each part other than config.toml reads under home, so a home that stopped
    /// answering holds the job here, before it commits.
    fn probe(&self) {
        if let Some(a) = &self.autostart {
            for (e, _) in &a.moved {
                let entry = a.dir.join(format!("{}.desktop", e.id));
                let _ = if e.user {
                    std::fs::read(&entry).map(drop)
                } else {
                    std::fs::metadata(&a.dir).map(drop)
                };
            }
        }
        if let Some(folder) = self.proxy.as_ref().and_then(|(file, _)| file.parent()) {
            let _ = std::fs::metadata(folder);
        }
        if let Some((conf, _)) = &self.region {
            let _ = std::fs::read(conf);
        }
    }

    /// Commits on `turn` once every part's reads are done and writes every part, or writes
    /// nothing when the loop gave up first.
    fn run(self, turn: &AtomicU8) -> Written {
        self.probe();
        let mut done = Written::default();
        if let Some((path, edit)) = self.config {
            done.config = Some(repriseconf::edit(&path, |text| {
                if turn_to(turn, COMMITTED) {
                    edit(text).map_err(Unwritten::Parse)
                } else {
                    Err(Unwritten::GaveUp)
                }
            }));
        }
        if !turn_to(turn, COMMITTED) {
            return done;
        }
        if let Some(a) = self.autostart {
            for (e, on) in a.moved {
                let r = autostart::set_enabled(&a.dir, &e, on, &a.desktops, &a.config_dirs);
                done.autostart.push((e.id, r));
            }
        }
        if let Some((file, vars)) = self.proxy {
            done.proxy = Some(reprisefs::proxy::write(&file, &vars));
        }
        if let Some((conf, choice)) = self.region {
            done.region = Some(reprisefs::region::save(&conf, &choice));
        }
        done
    }
}

impl SettingsApp {
    /// Takes in a press's late writes that landed, and says home does not answer while they are
    /// still out: false then, and nothing may be diffed against the sheet's applied values.
    pub(crate) fn press_ready(&mut self) -> bool {
        self.take_late_writes();
        if self.late_writes.is_some() {
            log::info!("a press waits for the writes still landing");
            self.fail(&tr!("apply-earlier-changes-still-saving"));
            return false;
        }
        true
    }

    /// Runs `writes` on [`SettingsApp::home`] and takes in what they wrote, waiting
    /// [`WRITE_WAIT`].
    pub(crate) fn write_home(&mut self, writes: Writes, sent: Sent) -> Pressed {
        if !self.press_ready() {
            return Pressed::Unanswered;
        }
        if writes.is_empty() {
            return Pressed::Done(true);
        }
        let turn = Arc::new(AtomicU8::new(RUNNING));
        let job_turn = turn.clone();
        self.late.writes_sent += 1;
        let seq = self.late.writes_sent;
        let answer = self.home().send(move || writes.run(&job_turn));
        if let Some(done) = answer.wait(WRITE_WAIT) {
            return Pressed::Done(self.written(seq, sent, done));
        }
        match answer.try_take() {
            Ok(done) => return Pressed::Done(self.written(seq, sent, done)),
            Err(TryRecvError::Disconnected) => {
                self.write_panicked();
                return Pressed::Done(false);
            }
            Err(TryRecvError::Empty) => {}
        }
        if turn_to(&turn, GAVE_UP) {
            self.home_unanswered();
            return Pressed::Unanswered;
        }
        log::info!("home is slow; the committed writes are taken in when they land");
        self.late_writes = Some(Late { seq, sent, answer });
        Pressed::Landing
    }

    fn home_unanswered(&mut self) {
        log::warn!("home does not answer; the changes stay unapplied");
        self.fail(&tr!("apply-home-does-not-answer"));
    }

    /// On a wake, and before a press: takes in a press's late writes once they land. Whether they
    /// did.
    pub(crate) fn take_late_writes(&mut self) -> bool {
        let Some(late) = &self.late_writes else {
            return false;
        };
        match late.answer.try_take() {
            Ok(done) => {
                let late = self.late_writes.take().expect("checked above");
                self.late_told = false;
                self.written(late.seq, late.sent, done);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.late_writes = None;
                self.late_told = false;
                self.write_panicked();
                true
            }
        }
    }

    fn write_panicked(&mut self) {
        log::warn!("the writes under home panicked");
        self.closing = false;
        self.close_by = None;
        self.fail(&tr!("apply-the-changes-could-not-be-saved"));
    }

    /// Whether a press's committed writes are still out past their wait.
    pub(crate) fn writes_late(&self) -> bool {
        self.late_writes.is_some()
    }

    /// Takes in `done`, the writes write job `seq` made for `sent`; each failure gets its box.
    /// Whether all were written.
    fn written(&mut self, seq: u64, sent: Sent, done: Written) -> bool {
        self.late.written = self.late.written.max(seq);
        let mut ok = true;
        match done.config {
            None => {}
            Some(Ok(Ok(text))) => {
                if let Some(want) = sent.want {
                    self.loaded = want;
                }
                // Read back here: the rename's own reread may have been asked before the job was
                // sent, and is then dropped as older than the write.
                self.wrote_config(text.clone());
                self.config_read(Ok(text));
            }
            Some(Ok(Err(Unwritten::GaveUp))) => ok = false,
            Some(Ok(Err(Unwritten::Parse(e)))) => {
                log::warn!(
                    "{} does not parse, refusing to rewrite it: {e}",
                    self.path.display()
                );
                self.fail(&tr!("apply-config-toml-does-not-parse-nothing"));
                ok = false;
            }
            Some(Err(e)) => {
                log::warn!("write {}: {e}", self.path.display());
                self.fail(&tr!("apply-config-toml-could-not-be-written"));
                ok = false;
            }
        }
        let mut changed = false;
        let mut failed = false;
        for (id, r) in done.autostart {
            match r {
                Ok(()) => changed = true,
                Err(e) => {
                    log::warn!("autostart {id}: {e}");
                    failed = true;
                }
            }
        }
        if failed {
            self.fail(&tr!("apply-the-autostart-entry-could-not-be"));
            ok = false;
        }
        if changed {
            self.rescan();
        }
        if let (Some(r), Some((want, vars))) = (done.proxy, sent.proxy) {
            ok &= self.proxy_written(r, want, vars);
        }
        if let (Some(r), Some(choice)) = (done.region, sent.region) {
            ok &= self.region_written(r, choice);
        }
        if !ok {
            // A close held for the writes shows the sheet again, with its changes.
            self.closing = false;
            self.close_by = None;
        }
        self.sync_apply();
        ok
    }
}
