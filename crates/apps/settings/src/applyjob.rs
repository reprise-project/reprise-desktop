//! Apply's and Restore Defaults' writes under home, run on [`SettingsApp::home`] in one job the
//! loop waits [`WRITE_WAIT`] for.
//!
//! The job reads what every part reads, commits, then writes every part. The loop gives up only on
//! a job that has not committed, which then writes nothing. A committed one that outlasts the wait
//! is taken in when it lands, before any later press; a close waits for it until the close wait,
//! then shows the sheet with a box, and a second close quits.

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

pub(crate) const WRITE_WAIT: Duration =
    if cfg!(test) { Duration::from_secs(2) } else { Duration::from_secs(3) };

pub(crate) type ConfigEdit = Box<dyn FnOnce(&str) -> Result<String, String> + Send>;

#[derive(Default)]
pub(crate) struct Writes {
    pub(crate) config: Option<(PathBuf, ConfigEdit)>,
    pub(crate) autostart: Option<Autostart>,
    pub(crate) proxy: Option<(PathBuf, Vec<(&'static str, String)>)>,
    pub(crate) region: Option<(PathBuf, Choice)>,
}

pub(crate) struct Autostart {
    pub(crate) dir: PathBuf,
    pub(crate) desktops: Vec<String>,
    pub(crate) config_dirs: Vec<PathBuf>,
    pub(crate) moved: Vec<(Entry, bool)>,
}

pub(crate) enum Unwritten {
    /// The error box's text.
    Refused(String),
    GaveUp,
}

/// A part never reached is None or missing.
#[derive(Default)]
pub(crate) struct Written {
    pub(crate) config: Option<Result<String, Unwritten>>,
    pub(crate) autostart: Vec<(String, std::io::Result<()>)>,
    pub(crate) proxy: Option<std::io::Result<()>>,
    pub(crate) region: Option<std::io::Result<()>>,
}

#[derive(Default)]
pub(crate) struct Sent {
    /// None for Restore Defaults, whose written text the sheet reads back in.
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pressed {
    /// Whether all were written.
    Done(bool),
    /// They committed and are still going; they are taken in when they land.
    Landing,
    /// Home did not answer and nothing was written; the box says so.
    Unanswered,
}

const RUNNING: u8 = 0;
const COMMITTED: u8 = 1;
const GAVE_UP: u8 = 2;

/// False when the other side moved it first.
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

    /// Before the commit, so a home that stopped answering holds the job here.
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

    /// Writes nothing when the loop gave up before the commit.
    fn run(self, turn: &AtomicU8) -> Written {
        self.probe();
        let mut done = Written::default();
        if let Some((path, edit)) = self.config {
            let mut late = false;
            let written = repriseconf::edit_config(&path, |text| {
                late = !turn_to(turn, COMMITTED);
                if late { Err(String::new()) } else { edit(text) }
            });
            done.config = Some(written.map_err(|why| match late {
                true => Unwritten::GaveUp,
                false => Unwritten::Refused(why),
            }));
        }
        if !turn_to(turn, COMMITTED) {
            return done;
        }
        if let Some(a) = self.autostart {
            for (e, on) in a.moved {
                let r = autostart::set_enabled(&a.dir, &e, on, &a.desktops, &a.config_dirs);
                done.autostart.push((e.name, r));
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
    /// False while a press's late writes are still out: nothing may be diffed against the applied
    /// values.
    pub(crate) fn press_ready(&mut self) -> bool {
        self.take_late_writes();
        if self.late_writes.is_some() {
            log::info!("a press waits for the writes still landing");
            self.fail(&tr!("apply-earlier-changes-still-saving"));
            return false;
        }
        true
    }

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

    /// On a wake, and before a press. Whether they landed.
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
        self.stay_open();
        self.fail(&tr!("apply-the-changes-could-not-be-saved"));
    }

    pub(crate) fn writes_late(&self) -> bool {
        self.late_writes.is_some()
    }

    /// Whether all were written; each failure gets its box.
    fn written(&mut self, seq: u64, sent: Sent, done: Written) -> bool {
        self.late.written = self.late.written.max(seq);
        let mut ok = true;
        match done.config {
            None => {}
            Some(Ok(text)) => {
                if let Some(want) = sent.want {
                    self.loaded = want;
                }
                // Read back here: the rename's own reread may have been asked before the job was
                // sent, and is then dropped as older than the write.
                self.wrote_config(text.clone());
                self.config_read(Ok(text));
            }
            Some(Err(Unwritten::GaveUp)) => ok = false,
            Some(Err(Unwritten::Refused(why))) => {
                self.fail(&why);
                ok = false;
            }
        }
        let mut changed = false;
        let mut failed = None;
        let mut names = Vec::new();
        for (name, r) in done.autostart {
            match r {
                Ok(()) => changed = true,
                Err(e) => {
                    log::warn!("autostart {name}: {e}");
                    names.push(name);
                    failed = Some(e);
                }
            }
        }
        if let (Some(e), Some(name)) = (failed, model::and_list(&names)) {
            let why = reprisekit::ioerr::why_ended(&e);
            let folder = self.user_autostart().display().to_string();
            self.fail(&tr!(
                "apply-the-autostart-entry-could-not-be",
                name = name,
                folder = folder,
                why = why
            ));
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
            self.stay_open();
        }
        self.sync_apply();
        ok
    }
}
