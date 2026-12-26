//! Your fingerprints through fprintd: reads, adds and deletes, each off the loop.

use std::sync::mpsc::{Receiver, TryRecvError};

use reprisebus::fprint::{self, Adding, Found, Refusal};
use reprisekit::controls::addfinger::Scan;
use reprisekit::controls::fingerprints::{Facts, Finger, Reader};
use reprisekit::tr;

#[derive(Clone, Copy)]
pub struct Sources {
    pub read: fn() -> Found,
    pub delete: fn(Option<&str>) -> Result<(), Refusal>,
    pub add: fn(&str, fprint::StopSignal, &mut dyn FnMut(Adding)) -> Ended,
}

impl Default for Sources {
    /// None under test, so nothing reaches the system bus.
    fn default() -> Sources {
        if cfg!(test) {
            Sources {
                read: || Found::NoService,
                delete: |_| Err(Refusal::Failed),
                add: |_, _, _| Err(Refusal::Failed),
            }
        } else {
            Sources {
                read: fprint::read,
                delete: fprint::delete,
                add: |finger, stop, tell| fprint::add(finger, stop, tell),
            }
        }
    }
}

pub type Ended = Result<(), Refusal>;

pub enum Msg {
    Step(Adding),
    Ended(Ended),
}

/// An add under way, started from the dialog of generation `from`. Dropping `stop` stops it.
pub struct Add {
    pub from: u64,
    pub rx: Receiver<Msg>,
    pub stop: fprint::Stop,
}

#[derive(Default)]
pub struct Fingers {
    pub found: Option<Found>,
    pub reading: Option<Receiver<Found>>,
    pub deleting: Option<Receiver<Ended>>,
    pub add: Option<Add>,
    /// A start for the dialog of generation `.0`, held until an earlier add lets the reader go.
    pub queued: Option<(u64, Finger)>,
    /// The generation the next Add a Fingerprint dialog opens with.
    pub opened: u64,
}

/// Why an add, or a delete, was turned down.
pub fn refusal(r: Refusal, adding: bool) -> String {
    match (r, adding) {
        (Refusal::NotAuthorized, true) => tr!("addfinger-refused-add"),
        (Refusal::NotAuthorized, false) => tr!("addfinger-refused-delete"),
        (Refusal::InUse, _) => tr!("addfinger-in-use"),
        (Refusal::TimedOut, _) => tr!("addfinger-timed-out"),
        (Refusal::Failed, true) => tr!("addfinger-failed-add"),
        (Refusal::Failed, false) => tr!("addfinger-failed-delete"),
    }
}

impl Fingers {
    pub fn facts(&self, yours: bool) -> Facts {
        let reader = match &self.found {
            None => Reader::Looking,
            Some(Found::NoService) => Reader::NoService,
            Some(Found::NoReader) => Reader::NoReader,
            Some(Found::NotAuthorized) => Reader::NotAuthorized,
            Some(Found::Silent) => Reader::Silent,
            Some(Found::Reader(r)) => Reader::Found {
                name: r.name.clone(),
                fingers: Finger::ALL
                    .into_iter()
                    .filter(|f| r.fingers.iter().any(|k| k == f.key()))
                    .collect(),
            },
        };
        Facts { reader, yours, busy: self.deleting.is_some() || self.add.is_some() }
    }

    /// A press of unknown count before the first read.
    pub fn scan(&self) -> (Scan, u32) {
        match &self.found {
            Some(Found::Reader(r)) if r.swipe => (Scan::Swipe, r.stages),
            Some(Found::Reader(r)) => (Scan::Press, r.stages),
            _ => (Scan::Press, 0),
        }
    }

    pub fn read_landed(&mut self) -> bool {
        let got = match self.reading.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => found,
            Some(Err(TryRecvError::Disconnected)) => {
                self.reading = None;
                return false;
            }
            _ => return false,
        };
        self.reading = None;
        self.found = Some(got);
        true
    }

    pub fn delete_landed(&mut self) -> Option<Ended> {
        let got = match self.deleting.as_ref()?.try_recv() {
            Ok(got) => got,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Refusal::Failed),
        };
        self.deleting = None;
        Some(got)
    }

    /// The add's generation, its steps since the last call, and how it ended once it has.
    pub fn add_landed(&mut self) -> Option<(u64, Vec<Adding>, Option<Ended>)> {
        let a = self.add.as_ref()?;
        let from = a.from;
        let mut steps = Vec::new();
        let ended = loop {
            match a.rx.try_recv() {
                Ok(Msg::Step(s)) => steps.push(s),
                Ok(Msg::Ended(r)) => break Some(r),
                Err(TryRecvError::Empty) => break None,
                Err(TryRecvError::Disconnected) => break Some(Err(Refusal::Failed)),
            }
        };
        if ended.is_some() {
            self.add = None;
        }
        (!steps.is_empty() || ended.is_some()).then_some((from, steps, ended))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn reader(fingers: &[&str]) -> Found {
        Found::Reader(fprint::Reader {
            name: "Virtual reader".into(),
            swipe: false,
            stages: 5,
            fingers: fingers.iter().map(|f| f.to_string()).collect(),
        })
    }

    #[test]
    fn your_fingers_list_in_hand_order_and_unknown_names_drop() {
        let f = Fingers {
            found: Some(reader(&["right-index-finger", "any", "left-thumb"])),
            ..Fingers::default()
        };
        assert_eq!(
            f.facts(true).reader,
            Reader::Found {
                name: "Virtual reader".into(),
                fingers: vec![Finger::LeftThumb, Finger::RightIndex],
            }
        );
        assert_eq!(Fingers::default().facts(true).reader, Reader::Looking);
        assert_eq!(f.scan(), (Scan::Press, 5));
    }

    #[test]
    fn an_add_under_way_tells_its_steps_then_ends_and_frees_the_page() {
        let (tx, rx) = channel();
        let (stop, _) = fprint::Stop::new();
        let mut f = Fingers {
            found: Some(reader(&[])),
            add: Some(Add { from: 3, rx, stop }),
            ..Fingers::default()
        };
        assert!(f.facts(true).busy);
        assert!(f.add_landed().is_none(), "nothing in yet");
        tx.send(Msg::Step(Adding::Started)).unwrap();
        let passed = Adding::Status { result: "enroll-stage-passed".into(), done: false };
        tx.send(Msg::Step(passed)).unwrap();
        let (from, steps, ended) = f.add_landed().expect("two steps");
        assert_eq!(from, 3);
        assert!(matches!(steps[..], [Adding::Started, Adding::Status { .. }]));
        assert!(ended.is_none() && f.add.is_some());
        tx.send(Msg::Ended(Err(Refusal::InUse))).unwrap();
        let (_, _, ended) = f.add_landed().expect("the end");
        assert_eq!(ended, Some(Err(Refusal::InUse)));
        assert!(!f.facts(true).busy);
    }
}
