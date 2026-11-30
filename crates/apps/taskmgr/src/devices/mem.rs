//! The memory modules as udev's DMI record lists them (`/run/udev/data/+dmi:id`), read without
//! root.

use std::collections::BTreeSet;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modules {
    /// In MT/s: the configured speed of the first module that has one, else its rated speed.
    pub speed: Option<u64>,
    /// Slots holding a module, and slots in all.
    pub slots: Option<(usize, usize)>,
    pub form_factor: Option<String>,
    pub kind: Option<String>,
}

/// The modules in udev's DMI record `s` (its `E:KEY=value` lines). Device numbers run across
/// every memory array while `MEMORY_ARRAY_NUM_DEVICES` counts one array's, so the slots are
/// the devices listed, or that count where more.
pub fn parse(s: &str) -> Modules {
    let props: Vec<(&str, &str)> = (s.lines())
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .collect();
    let get = |k: &str| props.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
    let devices: BTreeSet<usize> = (props.iter())
        .filter_map(|(k, _)| {
            k.strip_prefix("MEMORY_DEVICE_")?
                .split_once('_')?
                .0
                .parse()
                .ok()
        })
        .collect();
    let array = (props.iter())
        .filter(|(k, _)| *k == "MEMORY_ARRAY_NUM_DEVICES")
        .filter_map(|(_, v)| v.parse::<usize>().ok())
        .max()
        .unwrap_or(0);
    let slots = devices.len().max(array);
    let known = |v: &&str| !v.is_empty() && !matches!(*v, "Unknown" | "Other" | "Not Specified");
    let mut m = Modules::default();
    let mut used = 0;
    for i in devices {
        let dev = |f: &str| get(&format!("MEMORY_DEVICE_{i}_{f}"));
        let present = dev("PRESENT") != Some("0")
            && dev("SIZE").is_some_and(|s| s.parse::<u64>().is_ok_and(|b| b > 0));
        if !present {
            continue;
        }
        used += 1;
        m.speed = m.speed.or_else(|| {
            (dev("CONFIGURED_SPEED_MTS").or(dev("SPEED_MTS")))?
                .parse()
                .ok()
                .filter(|s| *s > 0)
        });
        m.form_factor = m
            .form_factor
            .or_else(|| dev("FORM_FACTOR").filter(known).map(Into::into));
        m.kind = m.kind.or_else(|| dev("TYPE").filter(known).map(Into::into));
    }
    m.slots = (slots > 0).then_some((used, slots));
    m
}

pub fn read(root: &Path) -> Modules {
    std::fs::read_to_string(root.join("run/udev/data/+dmi:id"))
        .map(|s| parse(&s))
        .unwrap_or_default()
}
