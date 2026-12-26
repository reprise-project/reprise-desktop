//! The open Status sheet's interface counters, read from sysfs once a second on a thread of
//! their own; dropping the [`Ticker`] stops it.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use repriseapp::listjob::StopOnDrop;
use reprisefs::netspeed::{Counters, read_iface};

pub struct Ticker {
    _stop: StopOnDrop,
    pub rx: Receiver<(Instant, Counters)>,
}

pub fn start(iface: String, wake: impl Fn() + Send + 'static) -> Ticker {
    let stop = StopOnDrop::default();
    let (tx, rx) = channel();
    let stopped = stop.flag();
    let run = move || {
        while !stopped.load(Ordering::Relaxed) {
            if let Some(c) = read_iface(Path::new("/"), &iface) {
                if tx.send((Instant::now(), c)).is_err() {
                    break;
                }
                wake();
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    };
    reprisebus::thread::start("net-speed", run);
    Ticker { _stop: stop, rx }
}
