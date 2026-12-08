//! Wi-Fi link speeds, which sysfs `speed` does not report, read from NetworkManager on a thread of
//! their own so a slow bus never holds the sampler. Each sample shows what the previous ask
//! brought back.

use std::collections::HashMap;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use reprisebus::mutex::lock;

/// An interface's bitrate in kbit/s, None when it has none to tell.
type Read = Box<dyn Fn(&str) -> Option<u32> + Send>;

pub struct Bitrates {
    read: Option<Read>,
    /// Each ask carries the [`Rates::clears`] it was made under.
    asks: Option<SyncSender<(u64, Vec<String>)>>,
    rates: Arc<Mutex<Rates>>,
}

#[derive(Default)]
struct Rates {
    /// In Mb/s, by interface name, as of the last answered ask.
    by_name: HashMap<String, u64>,
    /// How often the rates were forgotten: an answer to an ask made before the last time is
    /// dropped.
    clears: u64,
}

impl Rates {
    fn clear(&mut self) {
        self.by_name.clear();
        self.clears += 1;
    }
}

impl Bitrates {
    /// Bitrates read with `read`, on a thread started at the first [`ask`](Bitrates::ask).
    pub fn new(read: impl Fn(&str) -> Option<u32> + Send + 'static) -> Bitrates {
        Bitrates {
            read: Some(Box::new(read)),
            asks: None,
            rates: Arc::default(),
        }
    }

    /// Bitrates from NetworkManager on the system bus.
    pub fn from_network_manager() -> Bitrates {
        Bitrates::new(|iface| {
            let conn = reprisebus::system().ok()?;
            reprisebus::wait(reprisebus::wifi::bitrate(&conn, iface))
                .inspect_err(|e| log::debug!("no bitrate for {iface}: {e}"))
                .ok()
        })
    }

    /// Asks for `names`' bitrates; dropped while an earlier ask still waits for the thread. No
    /// names forgets the rates read and any answer still on its way.
    pub fn ask(&mut self, names: Vec<String>) {
        if names.is_empty() {
            lock(&self.rates).clear();
            return;
        }
        if self.asks.is_none() {
            let Some(read) = self.read.take() else { return };
            let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, Vec<String>)>(1);
            let rates = self.rates.clone();
            std::thread::Builder::new()
                .name("wifi-bitrates".into())
                .spawn(move || {
                    for (clears, names) in rx {
                        let found = (names.into_iter())
                            .filter_map(|n| {
                                let rate = mbps(read(&n)?)?;
                                Some((n, rate))
                            })
                            .collect();
                        let mut rates = lock(&rates);
                        if rates.clears == clears {
                            rates.by_name = found;
                        }
                    }
                })
                .ok();
            self.asks = Some(tx);
        }
        let clears = lock(&self.rates).clears;
        if let Some(tx) = &self.asks
            && let Err(TrySendError::Disconnected(_)) = tx.try_send((clears, names))
        {
            self.asks = None;
            lock(&self.rates).clear();
        }
    }

    /// Interface `name`'s link speed in Mb/s, as last read.
    pub fn get(&self, name: &str) -> Option<u64> {
        lock(&self.rates).by_name.get(name).copied()
    }
}

/// A bitrate in kbit/s as a link speed in whole Mb/s; None for 0, an adapter not associated.
pub fn mbps(kbit: u32) -> Option<u64> {
    Some(u64::from(kbit) / 1000).filter(|m| *m > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitrate_reads_in_whole_megabits_and_zero_is_none() {
        assert_eq!(mbps(0), None);
        assert_eq!(mbps(999), None, "under 1 Mb/s");
        assert_eq!(mbps(54_000), Some(54));
        assert_eq!(mbps(866_700), Some(866));
        assert_eq!(mbps(2_401_900), Some(2401));
    }

    #[test]
    fn asked_interfaces_get_their_rates_and_the_rest_none() {
        let mut b = Bitrates::new(|iface| match iface {
            "wlan0" => Some(130_000),
            "wlan1" => Some(0),
            _ => None,
        });
        assert_eq!(b.get("wlan0"), None, "nothing before an ask");
        b.ask(vec!["wlan0".into(), "wlan1".into(), "wlan2".into()]);
        reprisebus::testbus::until("the first answer", || b.get("wlan0").is_some());
        assert_eq!(b.get("wlan0"), Some(130));
        assert_eq!(b.get("wlan1"), None, "not associated");
        assert_eq!(b.get("wlan2"), None, "not known to NetworkManager");
    }

    #[test]
    fn an_answer_to_an_ask_made_before_the_rates_were_forgotten_is_dropped() {
        let (called_tx, called) = std::sync::mpsc::channel::<String>();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let mut b = Bitrates::new(move |iface| {
            called_tx.send(iface.into()).unwrap();
            gate.recv().unwrap();
            Some(54_000)
        });
        b.ask(vec!["wlan0".into()]);
        assert_eq!(called.recv().unwrap(), "wlan0");
        b.ask(Vec::new());
        release.send(()).unwrap();
        b.ask(vec!["wlan1".into()]);
        assert_eq!(called.recv().unwrap(), "wlan1");
        assert_eq!(
            b.get("wlan0"),
            None,
            "answered after the rates were forgotten"
        );
        release.send(()).unwrap();
        reprisebus::testbus::until("the second answer", || b.get("wlan1").is_some());
        assert_eq!(b.get("wlan1"), Some(54));
    }
}
