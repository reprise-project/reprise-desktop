//! Wi-Fi link speeds, which sysfs `speed` does not report, read from NetworkManager on a thread of
//! their own so a slow bus never holds the sampler. Each sample shows what the previous ask
//! brought back.

use std::collections::HashMap;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use reprisebus::mutex::lock;

/// In kbit/s.
type Read = Box<dyn Fn(&str) -> Option<u32> + Send>;

pub struct Bitrates {
    read: Option<Read>,
    asks: Option<SyncSender<Vec<String>>>,
    /// In Mb/s, by interface name, as of the last answered ask.
    rates: Arc<Mutex<HashMap<String, u64>>>,
}

impl Bitrates {
    /// The thread starts at the first [`ask`](Bitrates::ask).
    pub fn new(read: impl Fn(&str) -> Option<u32> + Send + 'static) -> Bitrates {
        Bitrates { read: Some(Box::new(read)), asks: None, rates: Arc::default() }
    }

    pub fn from_network_manager() -> Bitrates {
        Bitrates::new(|iface| {
            let conn = reprisebus::system().ok()?;
            reprisebus::wait(reprisebus::wifi::bitrate(&conn, iface))
                .inspect_err(|e| log::debug!("no bitrate for {iface}: {e}"))
                .ok()
        })
    }

    /// Dropped while an earlier ask still waits for the thread. No names forgets the rates read.
    pub fn ask(&mut self, names: Vec<String>) {
        if names.is_empty() {
            lock(&self.rates).clear();
            return;
        }
        if self.asks.is_none() {
            let Some(read) = self.read.take() else { return };
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<String>>(1);
            let rates = self.rates.clone();
            std::thread::Builder::new()
                .name("wifi-bitrates".into())
                .spawn(move || {
                    for names in rx {
                        let found = (names.into_iter())
                            .filter_map(|n| {
                                let rate = mbps(read(&n)?)?;
                                Some((n, rate))
                            })
                            .collect();
                        *lock(&rates) = found;
                    }
                })
                .ok();
            self.asks = Some(tx);
        }
        if let Some(tx) = &self.asks
            && let Err(TrySendError::Disconnected(_)) = tx.try_send(names)
        {
            self.asks = None;
            lock(&self.rates).clear();
        }
    }

    /// In Mb/s, as last read.
    pub fn get(&self, name: &str) -> Option<u64> {
        lock(&self.rates).get(name).copied()
    }
}

/// None for 0, an adapter not associated.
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
}
