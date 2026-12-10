//! The Performance page: a list of devices (the CPU, memory, each disk, network adapter and GPU,
//! and the sensors), each with a sparkline and its current figure, beside the picked device's
//! graphs and figures.

use std::cell::RefCell;
use std::collections::HashMap;

use repriseapp::detailslist::List;
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, KeyInput, Reply};
use reprisefs::netspeed;
use reprisekit::access::accesskit::NodeId;
use reprisekit::access::{self, ROOT, Tree};
use reprisekit::art::icons;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::{self, Form, Item, View};
use reprisekit::controls::listview::{self, Column, Group};
use reprisekit::controls::perfgraph::{self, History};
use reprisekit::controls::scrollview::{self, Frame, ScrollView};
use reprisekit::controls::tilelist::{self, Tile, TileList};
use reprisekit::controls::usagelist::{self, Row, RowAt};
use reprisekit::look::{Paint, widgets};
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::textedit::keysym;
use reprisekit::theme::{FontConfig, TextUnits};
use reprisekit::tr;

use crate::devices::{NetReading, PartReading, Source, disk, hwmon};
use crate::focus::{PanePart, Stop};
use crate::sample::Snapshot;
use crate::{HISTORY, TaskMgr, count_text};

/// The device list's width at most, and at least while the window is narrow.
pub const LIST_W: i32 = 250;
const LIST_MIN_W: i32 = 180;
/// A device row's height at 100% text: its sparkline, or its three lines of text.
const ROW_H: i32 = 58;
/// A row's sparkline, in the tile's icon slot.
const SPARK: (i32, i32) = (64, 46);
const PAD: i32 = 7;
/// The heading's line to the first group box: room for the box's caption, which stands 5 px
/// above its top edge, and a gap.
const HEADING_GAP: i32 = 12;
/// Room over a group box's rect for its caption at the top of the figures column.
const CAPTION_ROOM: i32 = 6;
/// A group box's insets round what it holds: the title band above, the edge elsewhere.
const GROUP_TOP: i32 = 16;
const GROUP_EDGE: i32 = 8;
const METER_GROUP_W: i32 = 84;
/// A figure row's top to the next one's.
const FIGURE_STEP: i32 = LINE_H + 2;
/// The least gap between a figure's label and its value on one line, and how far a value on
/// lines of its own stands in from its label.
const VALUE_GAP: i32 = 8;
const VALUE_INDENT: i32 = 12;
/// The warning icon under a figure, square, and its gap to the warning's text.
const WARN_ICON: i32 = 16;
const WARN_GAP: i32 = 4;
/// The figures column right of the graphs, and the least the graphs keep beside it.
const FIG_W: i32 = 250;
const GRAPHS_MIN_W: i32 = 300;
/// The least a graph row keeps of the height.
const GRAPH_MIN_H: i32 = 60;
/// Per-core graphs in a row before they wrap.
const CORES_PER_ROW: usize = 8;
/// The temperature a sensors sparkline tops out at.
const HOT: f64 = 100.0;
/// The least a rate graph's scale reaches, in bytes per second, so idle noise stays flat.
const DISK_FLOOR: f64 = 1_000_000.0;
const NET_FLOOR: f64 = 100_000.0;

/// A device on the list, as it is told apart from the others across samples.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Cpu,
    Memory,
    /// By kernel name.
    Disk(String),
    /// By interface name.
    Net(String),
    /// By card (`card1`).
    Gpu(String),
    Sensors,
}

/// What a device's pane holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pane {
    Cpu,
    Memory,
    Disk,
    Net,
    Gpu,
    Sensors,
}

impl Key {
    pub fn pane(&self) -> Pane {
        match self {
            Key::Cpu => Pane::Cpu,
            Key::Memory => Pane::Memory,
            Key::Disk(_) => Pane::Disk,
            Key::Net(_) => Pane::Net,
            Key::Gpu(_) => Pane::Gpu,
            Key::Sensors => Pane::Sensors,
        }
    }
}

/// A row of the device list: its title, the model under it, and its reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub key: Key,
    pub title: String,
    pub detail: String,
    pub figure: String,
    /// An adapter that is down.
    pub greyed: bool,
}

/// A device's histories past the CPU's and memory's, which [`TaskMgr`] keeps for the status bar.
#[derive(Clone, Debug, PartialEq)]
pub enum Hist {
    /// Active time as a fraction; read and write in bytes per second.
    Disk {
        active: History,
        read: History,
        write: History,
    },
    /// Bytes per second each way.
    Net { down: History, up: History },
    /// Busy share and the share of video memory in use.
    Gpu { busy: History, vram: History },
    /// The hottest temperature as a fraction of [`HOT`].
    Sensors { hottest: History },
}

pub struct Perf {
    pub list: TileList,
    pub devices: Vec<Device>,
    pub hist: HashMap<Key, Hist>,
    pub sensors: List,
    /// The figures column's scroll, and the device it scrolls for.
    pub figs: ScrollView,
    pub figs_for: Key,
    /// Counts the snapshots taken, so a layout is measured again only for a new one.
    pub taken: u64,
    pub measured: RefCell<Measured>,
}

/// What the page was last laid out for: the snapshot, device, page inside, text, font, scroll bar
/// width and scroll.
#[derive(Clone, Debug, PartialEq)]
struct MeasuredFor {
    taken: u64,
    key: Key,
    inner: Rect,
    u: TextUnits,
    fonts: FontConfig,
    bar: i32,
    scroll: i32,
}

impl MeasuredFor {
    /// Whether `other` shows the same device at the same size, text and look.
    fn same_view(&self, other: &MeasuredFor) -> bool {
        (self.key == other.key && self.inner == other.inner)
            && (self.u == other.u && self.fonts == other.fonts && self.bar == other.bar)
    }
}

/// The page's last layout, and the widest each figure's value has been since the device, size,
/// text or look changed. A figure wraps on its widest value, so one at the fit width does not flip
/// between one and two lines from sample to sample.
#[derive(Default)]
pub struct Measured {
    at: Option<MeasuredFor>,
    lay: Option<Layout>,
    widest: HashMap<&'static str, i32>,
}

impl Perf {
    pub fn new() -> Perf {
        let mut sensors = List::new(vec![
            Column::new(&tr!("sensor"), 170),
            Column {
                right: true,
                ..Column::new(&tr!("sensor-value"), 90)
            },
        ]);
        sensors.view.frame = true;
        let mut p = Perf {
            list: TileList::new(ROW_H),
            devices: Vec::new(),
            hist: HashMap::new(),
            sensors,
            figs: ScrollView::default(),
            figs_for: Key::Cpu,
            taken: 0,
            measured: RefCell::default(),
        };
        p.set_devices(devices(&Snapshot::default()));
        p
    }

    /// The device picked, the CPU before any is.
    pub fn selected(&self) -> &Key {
        (self.list.selected_row())
            .and_then(|i| self.devices.get(i))
            .map_or(&Key::Cpu, |d| &d.key)
    }

    fn set_devices(&mut self, devices: Vec<Device>) {
        let keep = self.selected().clone();
        self.list.entries = (0..devices.len()).map(tilelist::Entry::Row).collect();
        self.list.labels = devices.iter().map(|d| d.title.clone()).collect();
        let at = devices.iter().position(|d| d.key == keep).unwrap_or(0);
        self.list.select_row(Some(at));
        self.devices = devices;
    }

    /// Takes in a snapshot: each device's histories, the rows, and the sensors list.
    pub fn take(&mut self, s: &Snapshot) {
        self.taken += 1;
        let d = &s.devices;
        let mut seen = Vec::new();
        for r in &d.disks {
            let key = Key::Disk(r.disk.name.clone());
            let h = self.hist.entry(key.clone()).or_insert_with(|| Hist::Disk {
                active: History::new(HISTORY),
                read: History::unbounded(HISTORY),
                write: History::unbounded(HISTORY),
            });
            if let (
                Hist::Disk {
                    active,
                    read,
                    write,
                },
                Some(x),
            ) = (h, r.rates)
            {
                active.push(x.active);
                read.push(x.read as f64);
                write.push(x.write as f64);
            }
            seen.push(key);
        }
        for n in &d.nets {
            let key = Key::Net(n.adapter.name.clone());
            let h = self.hist.entry(key.clone()).or_insert_with(|| Hist::Net {
                down: History::unbounded(HISTORY),
                up: History::unbounded(HISTORY),
            });
            if let (Hist::Net { down, up }, Some(r)) = (h, n.rate) {
                down.push(r.down as f64);
                up.push(r.up as f64);
            }
            seen.push(key);
        }
        for g in &d.gpus {
            let key = Key::Gpu(g.card.card.clone());
            let h = self.hist.entry(key.clone()).or_insert_with(|| Hist::Gpu {
                busy: History::new(HISTORY),
                vram: History::new(HISTORY),
            });
            if let Hist::Gpu { busy, vram } = h {
                if let Some(b) = g.busy {
                    busy.push(b);
                }
                if let Some((u, t)) = g.vram {
                    vram.push(u as f64 / t as f64);
                }
            }
            seen.push(key);
        }
        let h = (self.hist.entry(Key::Sensors)).or_insert_with(|| Hist::Sensors {
            hottest: History::new(HISTORY),
        });
        if let Hist::Sensors { hottest } = h {
            hottest.push(hottest_of(&d.sensors).unwrap_or(0.0) / HOT);
        }
        seen.push(Key::Sensors);
        self.hist.retain(|k, _| seen.contains(k));
        self.set_devices(devices(s));
        self.set_sensors(&d.sensors);
    }

    fn set_sensors(&mut self, chips: &[hwmon::Chip]) {
        let mut rows = Vec::new();
        let mut groups = Vec::new();
        for c in chips {
            groups.push(Group {
                title: c.name.clone(),
                first: rows.len(),
            });
            if c.asleep {
                rows.push(row(&[&tr!("sensors-asleep"), ""]));
            }
            for r in &c.readings {
                rows.push(row(&[&r.label, &r.unit.text(r.value)]));
            }
        }
        let v = &mut self.sensors.view;
        v.top = v.top.min(rows.len().saturating_sub(1));
        v.rows = rows;
        v.groups = groups;
    }
}

fn row(cells: &[&str]) -> listview::Row {
    listview::Row {
        icon: None,
        cells: cells.iter().map(|c| c.to_string()).collect(),
    }
}

fn hottest_of(chips: &[hwmon::Chip]) -> Option<f64> {
    (chips.iter())
        .flat_map(|c| &c.readings)
        .filter(|r| r.unit == hwmon::Unit::Celsius)
        .map(|r| r.value)
        .reduce(f64::max)
}

fn pct(f: f64) -> String {
    tr!("percent", n = (f * 100.0).round() as u64)
}

fn meter_pct(f: f64) -> String {
    tr!("meter-percent", n = (f * 100.0).round())
}

fn celsius(v: f64) -> String {
    tr!("celsius", n = v.round() as i64)
}

/// `b` bytes in binary units to one place: "512 MB", "1.5 GB", "1.8 TB".
pub fn bytes_text(b: u64) -> String {
    const UNITS: [&str; 5] = ["b", "kb", "mb", "gb", "tb"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    let places = if u == 0 || v >= 100.0 {
        "whole"
    } else {
        "tenths"
    };
    tr!("bytes", n = v, places = places, unit = UNITS[u])
}

/// The least of 1, 2 or 5 times a power of ten at or above `v` and `floor`: a graph's scale.
pub fn nice_scale(v: f64, floor: f64) -> f64 {
    let v = v.max(floor).max(f64::MIN_POSITIVE);
    let e = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * e)
        .find(|s| *s >= v)
        .unwrap_or(10.0 * e)
}

/// The device list for snapshot `s`, CPU and memory first and the sensors last.
pub fn devices(s: &Snapshot) -> Vec<Device> {
    let d = &s.devices;
    let mut out = Vec::new();
    let cpu = s.cpu.map_or_else(String::new, pct);
    out.push(Device {
        key: Key::Cpu,
        title: tr!("device-cpu"),
        detail: d.cpu_name.clone(),
        figure: match d.cpu_temp {
            Some(t) if !cpu.is_empty() => format!("{cpu}  {}", celsius(t)),
            _ => cpu,
        },
        greyed: false,
    });
    let m = &s.mem;
    let (detail, figure) = if m.total == 0 {
        Default::default()
    } else {
        (
            match &d.modules.kind {
                Some(kind) => tr!(
                    "installed-kind",
                    size = bytes_text(m.total * 1024),
                    kind = kind.as_str()
                ),
                None => tr!("installed", size = bytes_text(m.total * 1024)),
            },
            tr!(
                "memory-figure",
                used = bytes_text(m.used() * 1024),
                percent = pct(m.used() as f64 / m.total as f64)
            ),
        )
    };
    out.push(Device {
        key: Key::Memory,
        title: tr!("device-memory"),
        detail,
        figure,
        greyed: false,
    });
    for (i, r) in d.disks.iter().enumerate() {
        out.push(Device {
            key: Key::Disk(r.disk.name.clone()),
            title: tr!(
                "device-disk",
                index = i.to_string(),
                name = r.disk.name.as_str()
            ),
            detail: r.disk.model.clone(),
            figure: match (r.rates, r.temp) {
                (Some(x), Some(t)) => format!("{}  {}", pct(x.active), celsius(t)),
                (Some(x), None) => pct(x.active),
                (None, _) => String::new(),
            },
            greyed: false,
        });
    }
    for n in &d.nets {
        let (detail, figure) = match n.rate {
            _ if !n.up => (String::new(), tr!("net-unavailable")),
            Some(r) => (
                tr!("tile-send", rate = netspeed::format(r.up)),
                tr!("tile-receive", rate = netspeed::format(r.down)),
            ),
            None => Default::default(),
        };
        out.push(Device {
            key: Key::Net(n.adapter.name.clone()),
            title: tr!(
                "device-net",
                kind = n.adapter.kind.label(),
                name = n.adapter.name.as_str()
            ),
            detail,
            figure,
            greyed: !n.up,
        });
    }
    for (i, g) in d.gpus.iter().enumerate() {
        let figure = match (g.asleep, g.busy) {
            (true, _) => tr!("gpu-asleep"),
            (false, None) => tr!("gpu-no-data"),
            (false, Some(b)) => match g.temp {
                Some(t) => format!("{}  {}", pct(b), celsius(t)),
                None => pct(b),
            },
        };
        out.push(Device {
            key: Key::Gpu(g.card.card.clone()),
            title: tr!("device-gpu", index = i.to_string()),
            detail: g.card.name.clone(),
            figure,
            greyed: false,
        });
    }
    out.push(Device {
        key: Key::Sensors,
        title: tr!("device-sensors"),
        detail: String::new(),
        figure: hottest_of(&d.sensors).map_or_else(|| tr!("sensors-none"), celsius),
        greyed: false,
    });
    out
}

/// A row of graphs: a meter's group id and title, then each graph's.
struct RowSpec {
    meter: Option<(&'static str, Text)>,
    graphs: &'static [(&'static str, Text)],
}

/// A title or label looked up when the page is built.
type Text = fn() -> String;

/// A figure row: its value's id, its label's id and the label.
type Figure = (&'static str, &'static str, Text);

/// A figure group: its id and title, then its rows.
type Figures = (&'static str, Text, &'static [Figure]);

struct Spec {
    rows: &'static [RowSpec],
    figures: &'static [Figures],
    note: bool,
}

fn spec(p: Pane) -> &'static Spec {
    match p {
        Pane::Cpu => &Spec {
            rows: &[RowSpec {
                meter: Some(("cpu_meter", || tr!("meter-cpu-meter"))),
                graphs: &[("cpu_history", || tr!("graph-cpu-history"))],
            }],
            figures: &[
                (
                    "processor",
                    || tr!("group-processor"),
                    &[
                        ("cpu_speed", "cpu_speed_label", || tr!("figure-cpu-speed")),
                        ("cpu_base", "cpu_base_label", || tr!("figure-cpu-base")),
                        ("sockets", "sockets_label", || tr!("figure-sockets")),
                        ("cores", "cores_label", || tr!("figure-cores")),
                        ("logical", "logical_label", || tr!("figure-logical")),
                        ("virt", "virt_label", || tr!("figure-virt")),
                        ("guest", "guest_label", || tr!("figure-guest")),
                    ],
                ),
                (
                    "totals",
                    || tr!("group-totals"),
                    &[
                        ("procs", "procs_label", || tr!("figure-procs")),
                        ("threads", "threads_label", || tr!("figure-threads")),
                        ("programs", "programs_label", || tr!("figure-programs")),
                        ("uptime", "uptime_label", || tr!("figure-uptime")),
                    ],
                ),
                (
                    "cpu_power",
                    || tr!("group-cpu-power"),
                    &[
                        ("cpu_temp", "cpu_temp_label", || tr!("figure-cpu-temp")),
                        ("cpu_fan", "cpu_fan_label", || tr!("figure-cpu-fan")),
                        ("cpu_watts", "cpu_watts_label", || tr!("figure-cpu-watts")),
                        ("cpu_driver", "cpu_driver_label", || {
                            tr!("figure-cpu-driver")
                        }),
                        ("cpu_governor", "cpu_governor_label", || {
                            tr!("figure-cpu-governor")
                        }),
                        ("cpu_epp", "cpu_epp_label", || tr!("figure-cpu-epp")),
                    ],
                ),
                (
                    "cache",
                    || tr!("group-cache"),
                    &[
                        ("l1", "l1_label", || tr!("figure-l1")),
                        ("l2", "l2_label", || tr!("figure-l2")),
                        ("l3", "l3_label", || tr!("figure-l3")),
                    ],
                ),
            ],
            note: false,
        },
        Pane::Memory => &Spec {
            rows: &[RowSpec {
                meter: Some(("mem_meter", || tr!("meter-mem-meter"))),
                graphs: &[("mem_history", || tr!("graph-mem-history"))],
            }],
            figures: &[
                (
                    "physical",
                    || tr!("group-physical"),
                    &[
                        ("mem_used", "mem_used_label", || tr!("figure-mem-used")),
                        ("mem_avail", "mem_avail_label", || tr!("figure-mem-avail")),
                        ("mem_committed", "mem_committed_label", || {
                            tr!("figure-mem-committed")
                        }),
                        ("mem_cached", "mem_cached_label", || {
                            tr!("figure-mem-cached")
                        }),
                        ("mem_total", "mem_total_label", || tr!("figure-mem-total")),
                    ],
                ),
                (
                    "modules",
                    || tr!("group-modules"),
                    &[
                        ("mem_speed", "mem_speed_label", || tr!("figure-mem-speed")),
                        ("mem_slots", "mem_slots_label", || tr!("figure-mem-slots")),
                        ("mem_form", "mem_form_label", || tr!("figure-mem-form")),
                        ("mem_type", "mem_type_label", || tr!("figure-mem-type")),
                    ],
                ),
                (
                    "swap",
                    || tr!("group-swap"),
                    &[
                        ("swap_used", "swap_used_label", || tr!("figure-swap-used")),
                        ("swap_free", "swap_free_label", || tr!("figure-swap-free")),
                        ("swap_total", "swap_total_label", || {
                            tr!("figure-swap-total")
                        }),
                    ],
                ),
            ],
            note: false,
        },
        Pane::Disk => &Spec {
            rows: &[
                RowSpec {
                    meter: None,
                    graphs: &[("disk_active_history", || tr!("graph-disk-active-history"))],
                },
                RowSpec {
                    meter: None,
                    graphs: &[
                        ("disk_read_history", || tr!("graph-disk-read-history")),
                        ("disk_write_history", || tr!("graph-disk-write-history")),
                    ],
                },
            ],
            figures: &[
                (
                    "activity",
                    || tr!("group-activity"),
                    &[
                        ("disk_active", "disk_active_label", || {
                            tr!("figure-disk-active")
                        }),
                        ("disk_response", "disk_response_label", || {
                            tr!("figure-disk-response")
                        }),
                        ("disk_read", "disk_read_label", || tr!("figure-disk-read")),
                        ("disk_write", "disk_write_label", || {
                            tr!("figure-disk-write")
                        }),
                    ],
                ),
                (
                    "disk_info",
                    || tr!("group-disk-info"),
                    &[
                        ("disk_size", "disk_size_label", || tr!("figure-disk-size")),
                        ("disk_formatted", "disk_formatted_label", || {
                            tr!("figure-disk-formatted")
                        }),
                        ("disk_system", "disk_system_label", || {
                            tr!("figure-disk-system")
                        }),
                        ("disk_type", "disk_type_label", || tr!("figure-disk-type")),
                        ("disk_link", "disk_link_label", || tr!("figure-disk-link")),
                        ("disk_temp", "disk_temp_label", || tr!("figure-disk-temp")),
                        ("disk_serial", "disk_serial_label", || {
                            tr!("figure-disk-serial")
                        }),
                        ("disk_wwn", "disk_wwn_label", || tr!("figure-disk-wwn")),
                    ],
                ),
                (
                    "disk_totals",
                    || tr!("group-disk-totals"),
                    &[
                        ("disk_read_total", "disk_read_total_label", || {
                            tr!("figure-disk-read-total")
                        }),
                        ("disk_written", "disk_written_label", || {
                            tr!("figure-disk-written")
                        }),
                    ],
                ),
            ],
            note: false,
        },
        Pane::Net => &Spec {
            rows: &[
                RowSpec {
                    meter: None,
                    graphs: &[("net_down_history", || tr!("graph-net-down-history"))],
                },
                RowSpec {
                    meter: None,
                    graphs: &[("net_up_history", || tr!("graph-net-up-history"))],
                },
            ],
            figures: &[
                (
                    "throughput",
                    || tr!("group-throughput"),
                    &[
                        ("net_down", "net_down_label", || tr!("figure-net-down")),
                        ("net_up", "net_up_label", || tr!("figure-net-up")),
                    ],
                ),
                (
                    "net_adapter",
                    || tr!("group-net-adapter"),
                    &[
                        ("net_name", "net_name_label", || tr!("figure-net-name")),
                        ("net_kind", "net_kind_label", || tr!("figure-net-kind")),
                        ("net_status", "net_status_label", || {
                            tr!("figure-net-status")
                        }),
                        ("net_speed", "net_speed_label", || tr!("figure-net-speed")),
                        ("net_mac", "net_mac_label", || tr!("figure-net-mac")),
                        ("net_v4", "net_v4_label", || tr!("figure-net-v4")),
                        ("net_v6", "net_v6_label", || tr!("figure-net-v6")),
                    ],
                ),
                (
                    "net_totals",
                    || tr!("group-net-totals"),
                    &[
                        ("net_rx", "net_rx_label", || tr!("figure-net-rx")),
                        ("net_tx", "net_tx_label", || tr!("figure-net-tx")),
                    ],
                ),
            ],
            note: false,
        },
        Pane::Gpu => &Spec {
            rows: &[
                RowSpec {
                    meter: Some(("gpu_meter", || tr!("meter-gpu-meter"))),
                    graphs: &[("gpu_history", || tr!("graph-gpu-history"))],
                },
                RowSpec {
                    meter: Some(("vram_meter", || tr!("meter-vram-meter"))),
                    graphs: &[("vram_history", || tr!("graph-vram-history"))],
                },
            ],
            figures: &[
                (
                    "gpu",
                    || tr!("group-gpu"),
                    &[
                        ("gpu_busy", "gpu_busy_label", || tr!("figure-gpu-busy")),
                        ("gpu_core", "gpu_core_label", || tr!("figure-gpu-core")),
                        ("gpu_mem_clock", "gpu_mem_clock_label", || {
                            tr!("figure-gpu-mem-clock")
                        }),
                        ("gpu_watts", "gpu_watts_label", || tr!("figure-gpu-watts")),
                        ("gpu_video", "gpu_video_label", || tr!("figure-gpu-video")),
                        ("gpu_temp", "gpu_temp_label", || tr!("figure-gpu-temp")),
                        ("gpu_fan", "gpu_fan_label", || tr!("figure-gpu-fan")),
                    ],
                ),
                (
                    "vram",
                    || tr!("group-vram"),
                    &[
                        ("vram_dedicated", "vram_dedicated_label", || {
                            tr!("figure-vram-dedicated")
                        }),
                        ("vram_shared", "vram_shared_label", || {
                            tr!("figure-vram-shared")
                        }),
                    ],
                ),
                (
                    "gpu_device",
                    || tr!("group-gpu-device"),
                    &[
                        ("gpu_driver", "gpu_driver_label", || {
                            tr!("figure-gpu-driver")
                        }),
                        ("gpu_bus", "gpu_bus_label", || tr!("figure-gpu-bus")),
                        ("gpu_link", "gpu_link_label", || tr!("figure-gpu-link")),
                    ],
                ),
            ],
            note: true,
        },
        Pane::Sensors => &Spec {
            rows: &[],
            figures: &[],
            note: false,
        },
    }
}

/// A group box and the rect inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boxed {
    pub group: Rect,
    pub inside: Rect,
}

/// `group`'s box and what it holds, its title band grown by `u`.
fn boxed(group: Rect, u: TextUnits) -> Boxed {
    let top = u.len(GROUP_TOP);
    Boxed {
        group,
        inside: Rect::new(
            group.x + GROUP_EDGE,
            group.y + top,
            (group.width - 2 * GROUP_EDGE).max(1),
            (group.height - top - GROUP_EDGE).max(1),
        ),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub meter: Option<Boxed>,
    pub graphs: Vec<Boxed>,
}

/// A figure's label and value: on one line, or with the value on lines of its own under the
/// label (`wrapped`) when it is too wide for the label's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FigureAt {
    /// Its value's id in the pane's [`Spec`].
    pub id: &'static str,
    pub label: Rect,
    pub value: Rect,
    pub wrapped: bool,
    /// Its warning under it ([`warning`]): the icon and the text.
    pub warn: Option<(Rect, Rect)>,
}

/// A figure group placed: its index in the pane's figures (one past them is the partitions
/// group), its box and its figures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub index: usize,
    pub group: Rect,
    pub rows: Vec<FigureAt>,
}

/// The figures column: its frame at 100% and its view in px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FigureColumn {
    pub frame: Frame,
    pub view: scrollview::Layout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub list: Rect,
    pub pane: Pane,
    /// How the rows that hold text grew.
    pub text: TextUnits,
    pub heading: Rect,
    pub rows: Vec<GraphRow>,
    /// The figure groups down the column, moved up by its scroll.
    pub figures: Vec<Placed>,
    pub column: Option<FigureColumn>,
    /// The column stands right of the graphs.
    pub beside: bool,
    /// The partitions, in the last group on the Disk pane.
    pub parts: Vec<RowAt>,
    pub note: Option<Rect>,
    /// The sensors list, on the Sensors pane.
    pub sensors: Option<Rect>,
}

/// What the figures column measures: the picked device's figures and partitions as `text` draws
/// them at `px`, and the scroll bar's width in px.
pub struct Content<'a> {
    pub values: Vec<(&'static str, String)>,
    pub parts: Vec<Row>,
    pub text: &'a TextRenderer,
    pub px: u32,
    pub bar: i32,
    /// Per figure, the widest its value has been ([`Measured`]); it decides the wrap.
    pub widest: HashMap<&'static str, i32>,
}

impl Content<'_> {
    /// Nothing to measure: a pane laid out for its graphs and lists alone.
    pub fn none(ctx: &Ctx) -> Content<'_> {
        Content {
            values: Vec::new(),
            parts: Vec::new(),
            text: &ctx.text,
            px: ctx.theme.fonts.size_px,
            bar: ctx.theme.controls().scroll,
            widest: HashMap::new(),
        }
    }

    fn value(&self, id: &str) -> Option<&str> {
        (self.values.iter())
            .find(|(i, _)| *i == id)
            .map(|(_, v)| v.as_str())
    }

    fn width(&self, s: &str) -> i32 {
        self.text.measure(s, false, self.px)
    }

    /// The width figure `id`'s value wraps on: its own, or the widest it has been.
    fn value_width(&self, id: &str, value: &str) -> i32 {
        let widest = self.widest.get(id).copied().unwrap_or(0);
        self.width(value).max(widest)
    }

    /// `s`'s lines wrapped to `w`, at least one.
    fn lines(&self, s: &str, w: i32) -> Vec<String> {
        let lines = reprisekit::text::wrap(self.text, s, w.max(1), self.px);
        if lines.is_empty() {
            vec![String::new()]
        } else {
            lines.into_iter().map(String::from).collect()
        }
    }
}

/// What `t` shows on the Performance page, measured with `ctx`'s text.
pub fn content<'a>(t: &TaskMgr, ctx: &'a Ctx) -> Content<'a> {
    Content {
        values: shown(t).values,
        parts: parts_shown(t),
        ..Content::none(ctx)
    }
}

/// The page laid out for `t`'s picked device in `inner`: [`layout`] on [`content`], measured
/// again only once the snapshot, device, size, text, look or scroll changed.
pub fn measured(t: &TaskMgr, ctx: &Ctx, inner: Rect) -> Layout {
    let key = t.perf.selected().clone();
    let at = MeasuredFor {
        taken: t.perf.taken,
        key,
        inner,
        u: ctx.theme.text,
        fonts: ctx.theme.fonts.clone(),
        bar: ctx.theme.controls().scroll,
        scroll: t.perf.figs.offset().1,
    };
    let mut m = t.perf.measured.borrow_mut();
    if m.at.as_ref() == Some(&at)
        && let Some(lay) = &m.lay
    {
        return lay.clone();
    }
    if !m.at.as_ref().is_some_and(|was| was.same_view(&at)) {
        m.widest.clear();
    }
    let mut c = content(t, ctx);
    for (id, v) in &c.values {
        let w = c.width(v);
        let widest = m.widest.entry(id).or_insert(w);
        *widest = (*widest).max(w);
    }
    c.widest = m.widest.clone();
    let lay = layout(inner, at.key.pane(), &c, at.scroll, at.u);
    m.at = Some(at);
    m.lay = Some(lay.clone());
    lay
}

/// The pane's figure groups stacked down a column, and how tall they are.
struct Stack {
    groups: Vec<Placed>,
    parts: Vec<RowAt>,
    height: i32,
}

/// The ids of the warning icon and text figure `id` may show under it.
fn warning(id: &str) -> Option<(&'static str, &'static str)> {
    (id == "disk_link").then_some(("disk_link_warn_icon", "disk_link_warn"))
}

/// Stacks the groups at (`x`, `y`), `w` wide. A figure takes one line while its value fits
/// right of its label, else its label's lines and then its value's, indented. A figure without
/// a value is left out, and one with a warning has it under it, indented.
fn stack(pane: Pane, c: &Content, (x, y): (i32, i32), w: i32, u: TextUnits) -> Stack {
    let sp = spec(pane);
    let (line_h, step) = (u.len(LINE_H), u.len(FIGURE_STEP));
    let lead = step - line_h;
    let (gap, indent) = (u.len(VALUE_GAP), u.len(VALUE_INDENT));
    let (ix, iw) = (x + GROUP_EDGE, (w - 2 * GROUP_EDGE).max(1));
    let tall = |n: usize| u.len(n as i32 * LINE_H);
    let mut s = Stack {
        groups: Vec::new(),
        parts: Vec::new(),
        height: 0,
    };
    let mut gy = y;
    let close = |s: &mut Stack, index: usize, bottom: i32, rows: Vec<FigureAt>, gy: &mut i32| {
        let group = Rect::new(x, *gy, w, bottom + GROUP_EDGE - *gy);
        s.groups.push(Placed { index, group, rows });
        s.height = group.bottom() - y;
        *gy = group.bottom() + PAD;
    };
    for (index, (_, _, figures)) in sp.figures.iter().enumerate() {
        let mut ry = gy + u.len(GROUP_TOP);
        let mut bottom = ry;
        let mut rows = Vec::new();
        for (id, _, label) in figures.iter() {
            let Some(value) = c.value(id) else {
                continue;
            };
            let label = label();
            let lw = c.width(&label);
            let mut at = if lw + gap + c.value_width(id, value) <= iw {
                FigureAt {
                    id,
                    label: Rect::new(ix, ry, lw, line_h),
                    value: Rect::new(ix + lw + gap, ry, iw - lw - gap, line_h),
                    wrapped: false,
                    warn: None,
                }
            } else {
                let label = Rect::new(ix, ry, iw, tall(c.lines(&label, iw).len()));
                let n = c.lines(value, iw - indent).len();
                FigureAt {
                    id,
                    label,
                    value: Rect::new(ix + indent, label.bottom(), iw - indent, tall(n)),
                    wrapped: true,
                    warn: None,
                }
            };
            bottom = at.value.bottom().max(at.label.bottom());
            if let Some(text) = warning(id).and_then(|(_, text)| c.value(text)) {
                let (wy, side) = (bottom + lead, u.len(WARN_ICON));
                let tx = ix + indent + side + u.len(WARN_GAP);
                let tw = (ix + iw - tx).max(1);
                let icon = Rect::new(ix + indent, wy, side, side);
                let text = Rect::new(tx, wy, tw, tall(c.lines(text, tw).len()));
                bottom = icon.bottom().max(text.bottom());
                at.warn = Some((icon, text));
            }
            ry = bottom + lead;
            rows.push(at);
        }
        close(&mut s, index, bottom, rows, &mut gy);
    }
    if pane == Pane::Disk && !c.parts.is_empty() {
        let py = gy + u.len(GROUP_TOP);
        let spacing = usagelist::Spacing {
            line: line_h,
            step,
            gap,
            between: lead + PAD,
        };
        s.parts = usagelist::layout(&c.parts, c.text, c.px, (ix, py), iw, spacing);
        let bottom = s.parts.last().map_or(py, |at| at.total.bottom());
        close(&mut s, sp.figures.len(), bottom, Vec::new(), &mut gy);
    }
    s
}

/// The page laid out in `inner` (the tab sheet's inside) for `pane`, its figures column showing
/// `c` scrolled down `scroll` (at 100%), its text rows grown by `u`.
///
/// The figures stand in a column right of the graphs once the pane is wide enough for both,
/// else under them, as tall as they are as far as the graphs keep [`GRAPH_MIN_H`] a row. The
/// column scrolls when they don't fit.
pub fn layout(inner: Rect, pane: Pane, c: &Content, scroll: i32, u: TextUnits) -> Layout {
    let list_w = (inner.width * 2 / 5).clamp(u.len(LIST_MIN_W), u.len(LIST_W));
    let list = Rect::new(inner.x, inner.y, list_w.min(inner.width / 2), inner.height);
    let px = list.right() + PAD;
    let r = Rect::new(px, inner.y, (inner.right() - px).max(1), inner.height);
    let sp = spec(pane);
    let line_h = u.len(LINE_H);
    let heading = Rect::new(r.x, r.y, r.width, line_h);
    let top = heading.bottom() + u.len(HEADING_GAP);
    let room = (r.bottom() - top).max(1);
    let n = sp.rows.len() as i32;
    let note_h = if sp.note { line_h + PAD } else { 0 };
    let graphs_min = n * u.len(GRAPH_MIN_H) + (n - 1).max(0) * PAD + note_h;
    let fig_w = u.len(FIG_W);
    let has_figures = !sp.figures.is_empty();
    let beside = has_figures && r.width >= u.len(GRAPHS_MIN_W) + PAD + fig_w;
    let (view, graphs) = if !has_figures {
        (None, Rect::new(r.x, top, r.width, room))
    } else if beside {
        let view = Rect::new(r.right() - fig_w, top, fig_w, room);
        let graphs = Rect::new(r.x, top, (view.x - PAD - r.x).max(1), room);
        (Some(view), graphs)
    } else {
        let full = u.len(CAPTION_ROOM) + stack(pane, c, (r.x, 0), r.width, u).height;
        let h = full.min(room - graphs_min - PAD).max(line_h);
        let view = Rect::new(r.x, r.bottom() - h, r.width, h);
        let graphs = Rect::new(r.x, top, r.width, (view.y - PAD - top).max(1));
        (Some(view), graphs)
    };
    let mut figures = Vec::new();
    let mut parts = Vec::new();
    let column = view.map(|v| {
        let room = u.len(CAPTION_ROOM);
        let inside = u.within_rect(v);
        let bar = u.design(c.bar);
        // The frame at 100% decides whether the bar shows, as rounding to it can add a pixel
        // the px column lacks; the groups then fill what it leaves, never reaching across.
        let frame_for = |w: i32, beside_bar: bool| Frame {
            inside,
            reach: (
                inside.right() - if beside_bar { bar } else { 0 },
                inside.y + u.design(room + stack(pane, c, (v.x, 0), w, u).height),
            ),
            bar,
            edge: 0,
        };
        let mut w = v.width;
        let mut frame = frame_for(w, false);
        if frame.bars().0 {
            w = (v.width - c.bar).max(1);
            frame = frame_for(w, true);
        }
        let down = scroll.clamp(0, frame.range().1);
        let s = stack(pane, c, (v.x, v.y + room - u.len(down)), w, u);
        figures = s.groups;
        parts = s.parts;
        FigureColumn {
            frame,
            view: scrollview::layout(&frame, v, c.bar),
        }
    });
    let note = sp
        .note
        .then(|| Rect::new(graphs.x, graphs.bottom() - line_h, graphs.width, line_h));
    let rows_bottom = note.map_or(graphs.bottom(), |n| n.y - PAD);
    let rows = (sp.rows.iter().enumerate())
        .map(|(i, rs)| {
            let row_h = ((rows_bottom - top - (n - 1) * PAD) / n.max(1)).max(2);
            let y = top + i as i32 * (row_h + PAD);
            let meter = rs
                .meter
                .map(|_| boxed(Rect::new(graphs.x, y, u.len(METER_GROUP_W), row_h), u));
            let gx = meter.map_or(graphs.x, |m| m.group.right() + PAD);
            let k = rs.graphs.len() as i32;
            let gw = ((graphs.right() - gx - (k - 1) * PAD) / k.max(1)).max(1);
            let graphs = (0..k)
                .map(|j| boxed(Rect::new(gx + j * (gw + PAD), y, gw, row_h), u))
                .collect();
            GraphRow { meter, graphs }
        })
        .collect();
    let sensors =
        (pane == Pane::Sensors).then(|| Rect::new(r.x, top, r.width, (r.bottom() - top).max(1)));
    Layout {
        list,
        pane,
        text: u,
        heading,
        rows,
        figures,
        column,
        beside,
        parts,
        note,
        sensors,
    }
}

/// The ids of the items the figures column leaves in place: the heading, the note and every
/// pane's meters and graphs.
pub const FIXED: &[&str] = &[
    "heading",
    "note",
    "cpu_meter",
    "cpu_history",
    "mem_meter",
    "mem_history",
    "disk_active_history",
    "disk_read_history",
    "disk_write_history",
    "net_down_history",
    "net_up_history",
    "gpu_meter",
    "gpu_history",
    "vram_meter",
    "vram_history",
];

/// The form items of `lay`'s pane: heading, group boxes, figure labels and values, note. The
/// form is at 100% and grows by `u`, onto the rects of `lay`, which are at the text size.
pub fn form_items(lay: &Layout, u: TextUnits) -> Vec<Item> {
    let sp = spec(lay.pane);
    let at_100 = |r: Rect| u.within_rect(r);
    let mut items = vec![Item::label("heading", at_100(lay.heading), "")];
    for (rs, row) in sp.rows.iter().zip(&lay.rows) {
        if let (Some((id, title)), Some(m)) = (rs.meter, row.meter) {
            items.push(Item::group(id, at_100(m.group), &title()));
        }
        for ((id, title), g) in rs.graphs.iter().zip(&row.graphs) {
            items.push(Item::group(id, at_100(g.group), &title()));
        }
    }
    for f in &lay.figures {
        let r = at_100(f.group);
        let Some((id, title, rows)) = sp.figures.get(f.index) else {
            items.push(Item::group("partitions", r, &tr!("group-partitions")));
            continue;
        };
        items.push(Item::group(id, r, &title()));
        for at in &f.rows {
            let Some((value, label_id, label)) = rows.iter().find(|(v, ..)| *v == at.id) else {
                continue;
            };
            let (lr, vr) = (at_100(at.label), at_100(at.value));
            if at.wrapped {
                items.push(Item::lines(label_id, lr, &[&label()]));
                items.push(Item::lines(value, vr, &[""]));
            } else {
                items.push(Item::label(label_id, lr, &label()));
                items.push(Item::aligned(value, vr, "", Align::Right));
            }
            if let (Some((icon_id, text_id)), Some((icon, text))) = (warning(at.id), at.warn) {
                let art = |px| icons::sized(&[&icons::WARNING], px);
                let (one, two) = (art(WARN_ICON), art(2 * WARN_ICON));
                items.push(Item::sharp_picture(icon_id, at_100(icon), one, two));
                items.push(Item::lines(text_id, at_100(text), &[""]));
            }
        }
    }
    if let Some(n) = lay.note {
        items.push(Item::label("note", at_100(n), ""));
    }
    items
}

/// `form` scrolled as `lay`'s figures column shows it: everything but [`FIXED`] draws inside
/// the column.
pub fn set_view(form: &mut Form, lay: &Layout) {
    form.view = (lay.column).map(|c| View {
        rect: c.frame.clip(),
        keep: FIXED,
    });
}

/// What a pane's row shows: its meter's fill and value, and each graph's lines.
pub struct Art {
    pub meter: Option<(f64, String)>,
    pub graphs: Vec<Vec<History>>,
}

/// The rate graph title with its scale: "Read (scale 10 MB/s)".
fn scaled_title(title: &str, scale: f64) -> String {
    tr!(
        "scaled-title",
        title = title,
        scale = netspeed::format(scale as u64)
    )
}

/// The figures, titles and graphs of the device `t` has picked.
pub struct Shown {
    pub values: Vec<(&'static str, String)>,
    pub art: Vec<Art>,
}

fn or_dash(v: Option<String>) -> String {
    v.unwrap_or_else(|| "-".into())
}

/// Memory in use as a meter writes it: MB under a gigabyte, else GB to one place.
fn mem_text(kb: u64) -> String {
    if kb < 1024 * 1024 {
        tr!("unit-mb", mb = kb / 1024)
    } else {
        tr!("unit-gb", gb = kb as f64 / (1024.0 * 1024.0))
    }
}

/// A speed in kHz as "3.14 GHz", or under a gigahertz as "800 MHz".
fn khz_text(khz: u64) -> String {
    if khz >= 1_000_000 {
        tr!("unit-ghz", ghz = khz as f64 / 1e6)
    } else {
        tr!("unit-mhz", mhz = khz / 1000)
    }
}

/// Seconds as days, hours, minutes and seconds: "3:04:05:06".
pub(crate) fn uptime_text(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    tr!(
        "uptime",
        days = d,
        hours = format!("{h:02}"),
        minutes = format!("{m:02}"),
        seconds = format!("{s:02}")
    )
}

/// A link speed in Mb/s: "100 Mb/s", "1 Gb/s", "2.5 Gb/s".
fn link_text(mbps: u64) -> String {
    if mbps >= 1000 {
        tr!("unit-gbps", gbps = mbps as f64 / 1000.0)
    } else {
        tr!("unit-mbps", mbps = mbps)
    }
}

/// A disk's link: "PCIe 4.0 x4", "PCIe 3.0 x2 (supports 4.0 x4)", "SATA 6 Gb/s", "USB 5 Gb/s".
fn disk_link_text(l: disk::Link) -> String {
    match l {
        disk::Link::Pcie { now: (g, w), max } => {
            let (generation, width) = (u64::from(g), u64::from(w));
            match max.filter(|&(mg, mw)| mg > g || mw > w) {
                Some((mg, mw)) => tr!(
                    "disk-link-pcie-below",
                    generation = generation,
                    width = width,
                    max_generation = u64::from(mg),
                    max_width = u64::from(mw)
                ),
                None => tr!("pcie-link", generation = generation, width = width),
            }
        }
        disk::Link::Sata(mbps) => tr!("disk-link-sata", speed = link_text(mbps.into())),
        disk::Link::Usb(mbps) => tr!("disk-link-usb", speed = link_text(mbps.into())),
    }
}

/// Why a disk's link holds it back.
fn bottleneck_text(b: disk::Bottleneck) -> String {
    match b {
        disk::Bottleneck::Lanes { now, of } => {
            tr!("disk-link-lanes", now = u64::from(now), of = u64::from(of))
        }
        disk::Bottleneck::Slot { slot, drive } => tr!(
            "disk-link-slot",
            generation = u64::from(slot.0),
            width = u64::from(slot.1),
            drive_generation = u64::from(drive.0),
            drive_width = u64::from(drive.1)
        ),
        disk::Bottleneck::Usb2 => tr!("disk-link-usb2"),
    }
}

/// A memory module's speed: "5600 MT/s".
fn transfers_text(mts: u64) -> String {
    tr!("unit-mts", mts = mts)
}

/// A disk's response time: "0.4 ms".
fn ms_text(ms: f64) -> String {
    tr!("unit-ms", ms = ms)
}

fn yes_no(b: bool) -> String {
    if b { tr!("value-yes") } else { tr!("value-no") }
}

fn of_total(used: String, total: String) -> String {
    tr!("used-of-total", used = used, total = total)
}

fn watts(w: f64) -> String {
    hwmon::Unit::Watts.text(w)
}

pub fn shown(t: &TaskMgr) -> Shown {
    let s = &t.snap;
    let d = &s.devices;
    let key = t.perf.selected().clone();
    let hist = t.perf.hist.get(&key);
    let mut values: Vec<(&'static str, String)> = Vec::new();
    let mut art = Vec::new();
    let kb = |v: u64| bytes_text(v * 1024);
    match &key {
        Key::Cpu => {
            let cpu = t.cpu.latest().unwrap_or(0.0);
            let (l, live) = (&d.cpu, &d.cpu_live);
            let count = |n: usize| (n > 0).then(|| count_text(n as u64));
            let cache = |i: usize| or_dash(l.caches[i].map(bytes_text));
            values.extend([
                ("heading", d.cpu_name.clone()),
                ("cpu_speed", or_dash(live.khz.map(khz_text))),
                ("cpu_base", or_dash(l.base_khz.map(khz_text))),
                ("sockets", or_dash(count(l.sockets))),
                ("cores", or_dash(count(l.cores))),
                (
                    "logical",
                    or_dash(count(l.logical).or_else(|| count(t.cores.len()))),
                ),
                ("virt", or_dash(l.virtualization.map(String::from))),
                ("guest", yes_no(l.guest)),
                ("procs", count_text(s.procs.len() as u64)),
                ("threads", count_text(s.threads())),
                (
                    "programs",
                    count_text(crate::apptree::programs(&t.forest) as u64),
                ),
                ("uptime", or_dash(live.uptime_secs.map(uptime_text))),
                ("cpu_temp", or_dash(d.cpu_temp.map(celsius))),
                (
                    "cpu_fan",
                    or_dash(d.cpu_fan.map(|v| hwmon::Unit::Rpm.text(v))),
                ),
                ("cpu_watts", or_dash(live.watts.map(watts))),
                ("cpu_driver", or_dash(l.driver.clone())),
                ("cpu_governor", or_dash(live.governor.clone())),
                ("cpu_epp", or_dash(live.energy_preference.clone())),
                ("l1", cache(0)),
                ("l2", cache(1)),
                ("l3", cache(2)),
            ]);
            art.push(Art {
                meter: Some((cpu, meter_pct(cpu))),
                graphs: vec![vec![t.cpu.clone()]],
            });
        }
        Key::Memory => {
            let m = &s.mem;
            let used = if m.total == 0 {
                0.0
            } else {
                m.used() as f64 / m.total as f64
            };
            let mo = &d.modules;
            values.extend([
                ("heading", tr!("installed", size = kb(m.total))),
                ("mem_used", kb(m.used())),
                ("mem_avail", kb(m.available)),
                ("mem_committed", kb(m.committed)),
                ("mem_cached", kb(m.cached)),
                ("mem_total", kb(m.total)),
                ("mem_speed", or_dash(mo.speed.map(transfers_text))),
                (
                    "mem_slots",
                    or_dash(
                        mo.slots
                            .map(|(u, n)| of_total(u.to_string(), n.to_string())),
                    ),
                ),
                ("mem_form", or_dash(mo.form_factor.clone())),
                ("mem_type", or_dash(mo.kind.clone())),
                ("swap_used", kb(m.swap_used())),
                ("swap_free", kb(m.swap_free)),
                ("swap_total", kb(m.swap_total)),
            ]);
            art.push(Art {
                meter: Some((used, mem_text(m.used()))),
                graphs: vec![vec![t.mem.clone(), t.swap.clone()]],
            });
        }
        Key::Disk(name) => {
            let r = d.disks.iter().find(|r| &r.disk.name == name);
            let rates = r.and_then(|r| r.rates);
            let heading = r.map_or_else(String::new, |r| match r.disk.model.as_str() {
                "" => r.disk.name.clone(),
                m => format!("{m} ({})", r.disk.name),
            });
            let kind = |k: disk::Kind| match k {
                disk::Kind::Nvme => tr!("disk-nvme"),
                disk::Kind::Ssd => tr!("disk-ssd"),
                disk::Kind::Hdd => tr!("disk-hdd"),
                disk::Kind::Removable => tr!("disk-removable"),
                disk::Kind::Sd => tr!("disk-sd"),
                disk::Kind::Emmc => tr!("disk-emmc"),
            };
            values.extend([
                ("heading", heading),
                ("disk_active", or_dash(rates.map(|x| pct(x.active)))),
                (
                    "disk_response",
                    or_dash((rates.and_then(|x| x.response_ms)).map(ms_text)),
                ),
                (
                    "disk_read",
                    or_dash(rates.map(|x| netspeed::format(x.read))),
                ),
                (
                    "disk_write",
                    or_dash(rates.map(|x| netspeed::format(x.write))),
                ),
                ("disk_size", or_dash(r.map(|r| bytes_text(r.disk.bytes)))),
                (
                    "disk_formatted",
                    or_dash(r.and_then(|r| r.formatted()).map(bytes_text)),
                ),
                ("disk_system", or_dash(r.map(|r| yes_no(r.system)))),
                ("disk_type", or_dash(r.map(|r| kind(r.disk.kind)))),
                ("disk_temp", or_dash(r.and_then(|r| r.temp).map(celsius))),
                (
                    "disk_serial",
                    or_dash(r.and_then(|r| r.disk.serial.clone())),
                ),
                ("disk_wwn", or_dash(r.and_then(|r| r.disk.wwn.clone()))),
                (
                    "disk_read_total",
                    or_dash(r.map(|r| bytes_text(r.read_total))),
                ),
                (
                    "disk_written",
                    or_dash(r.map(|r| bytes_text(r.written_total))),
                ),
            ]);
            if let Some(link) = r.and_then(|r| r.disk.link) {
                values.push(("disk_link", disk_link_text(link)));
            }
            if let Some(b) = r.and_then(|r| r.disk.bottleneck) {
                values.push(("disk_link_warn", bottleneck_text(b)));
            }
            if let Some(Hist::Disk {
                active,
                read,
                write,
            }) = hist
            {
                let (rs, ws) = (
                    nice_scale(read.peak(), DISK_FLOOR),
                    nice_scale(write.peak(), DISK_FLOOR),
                );
                values.push((
                    "disk_read_history",
                    scaled_title(&tr!("graph-disk-read-history"), rs),
                ));
                values.push((
                    "disk_write_history",
                    scaled_title(&tr!("graph-disk-write-history"), ws),
                ));
                art.push(Art {
                    meter: None,
                    graphs: vec![vec![active.clone()]],
                });
                art.push(Art {
                    meter: None,
                    graphs: vec![vec![read.scaled(rs)], vec![write.scaled(ws)]],
                });
            }
        }
        Key::Net(name) => {
            let n = d.nets.iter().find(|n| &n.adapter.name == name);
            let rate = n.and_then(|n| n.rate);
            let status = |n: &NetReading| match n.up {
                true => tr!("net-connected"),
                false => tr!("net-disconnected"),
            };
            values.extend([
                (
                    "heading",
                    n.map_or_else(String::new, |n| {
                        tr!(
                            "adapter-heading",
                            kind = n.adapter.kind.label(),
                            name = n.adapter.name.as_str()
                        )
                    }),
                ),
                ("net_down", or_dash(rate.map(|r| netspeed::format(r.down)))),
                ("net_up", or_dash(rate.map(|r| netspeed::format(r.up)))),
                ("net_name", or_dash(n.map(|n| n.adapter.name.clone()))),
                ("net_kind", or_dash(n.map(|n| n.adapter.kind.label()))),
                ("net_status", or_dash(n.map(status))),
                ("net_speed", or_dash(n.and_then(|n| n.speed).map(link_text))),
                ("net_mac", or_dash(n.and_then(|n| n.hw_address.clone()))),
                (
                    "net_v4",
                    or_dash(n.and_then(|n| n.addresses.v4).map(|a| a.to_string())),
                ),
                (
                    "net_v6",
                    or_dash(n.and_then(|n| n.addresses.v6).map(|a| a.to_string())),
                ),
                ("net_rx", or_dash(n.map(|n| bytes_text(n.total.rx)))),
                ("net_tx", or_dash(n.map(|n| bytes_text(n.total.tx)))),
            ]);
            if let Some(Hist::Net { down, up }) = hist {
                let (ds, us) = (
                    nice_scale(down.peak(), NET_FLOOR),
                    nice_scale(up.peak(), NET_FLOOR),
                );
                values.push((
                    "net_down_history",
                    scaled_title(&tr!("graph-net-down-history"), ds),
                ));
                values.push((
                    "net_up_history",
                    scaled_title(&tr!("graph-net-up-history"), us),
                ));
                art.push(Art {
                    meter: None,
                    graphs: vec![vec![down.scaled(ds)]],
                });
                art.push(Art {
                    meter: None,
                    graphs: vec![vec![up.scaled(us)]],
                });
            }
        }
        Key::Gpu(card) => {
            let g = d.gpus.iter().find(|g| &g.card.card == card);
            let vram = g.and_then(|g| g.vram);
            let note = match g {
                Some(g) if g.asleep => tr!("gpu-note-asleep"),
                Some(g) if g.source == Source::None => tr!("gpu-note-no-data"),
                Some(g) if g.source == Source::OwnProcesses && t.uid != 0 => {
                    tr!("gpu-note-own-processes")
                }
                _ => String::new(),
            };
            let busy = g.and_then(|g| g.busy);
            let x = g.map(|g| &g.extra);
            let mhz = |v: u64| khz_text(v * 1000);
            let mem = |m: (u64, u64)| of_total(bytes_text(m.0), bytes_text(m.1));
            values.extend([
                (
                    "heading",
                    g.map_or_else(String::new, |g| {
                        format!("{} ({})", g.card.name, g.card.driver)
                    }),
                ),
                ("gpu_busy", or_dash(busy.map(pct))),
                ("gpu_core", or_dash(x.and_then(|x| x.core_mhz).map(mhz))),
                ("gpu_mem_clock", or_dash(x.and_then(|x| x.mem_mhz).map(mhz))),
                ("gpu_watts", or_dash(x.and_then(|x| x.watts).map(watts))),
                ("gpu_video", or_dash(x.and_then(|x| x.video).map(pct))),
                ("gpu_temp", or_dash(g.and_then(|g| g.temp).map(celsius))),
                ("gpu_fan", or_dash(g.and_then(|g| g.fan.clone()))),
                ("vram_dedicated", or_dash(vram.map(mem))),
                ("vram_shared", or_dash(x.and_then(|x| x.shared).map(mem))),
                ("gpu_driver", or_dash(g.map(|g| g.card.driver.clone()))),
                ("gpu_bus", or_dash(g.and_then(|g| g.card.pci.clone()))),
                (
                    "gpu_link",
                    or_dash((x.and_then(|x| x.link)).map(|(g, w)| {
                        tr!("pcie-link", generation = u64::from(g), width = u64::from(w))
                    })),
                ),
                ("note", note),
            ]);
            if let Some(Hist::Gpu { busy: bh, vram: vh }) = hist {
                let b = busy.unwrap_or(0.0);
                let v = vram.map_or(0.0, |(u, t)| u as f64 / t as f64);
                art.push(Art {
                    meter: Some((b, busy.map_or_else(|| "-".into(), meter_pct))),
                    graphs: vec![vec![bh.clone()]],
                });
                art.push(Art {
                    meter: Some((
                        v,
                        vram.map_or_else(|| "-".into(), |(u, _)| mem_text(u >> 10)),
                    )),
                    graphs: vec![vec![vh.clone()]],
                });
            }
        }
        Key::Sensors => {
            let n = d.sensors.len();
            let heading = match n {
                0 => tr!("sensors-heading-none"),
                n => tr!("sensors-heading", count = n),
            };
            values.push(("heading", heading));
        }
    }
    Shown { values, art }
}

/// Graph rects for `n` per-core graphs inside `r`, in rows of up to [`CORES_PER_ROW`].
pub fn core_rects(r: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = n.min(CORES_PER_ROW) as i32;
    let rows = n.div_ceil(CORES_PER_ROW) as i32;
    let gap = 3;
    let w = ((r.width - gap * (cols - 1)) / cols).max(1);
    let h = ((r.height - gap * (rows - 1)) / rows).max(1);
    (0..n as i32)
        .map(|i| {
            Rect::new(
                r.x + (i % cols) * (w + gap),
                r.y + (i / cols) * (h + gap),
                w,
                h,
            )
        })
        .collect()
}

/// The rect the CPU history graph fills, where its menu opens.
pub fn cpu_graph(lay: &Layout) -> Option<Rect> {
    (lay.pane == Pane::Cpu)
        .then(|| lay.rows.first()?.graphs.first().map(|g| g.group))
        .flatten()
}

/// Device `i`'s sparkline: its main history, or a rate's lines on a shared scale.
fn spark(t: &TaskMgr, i: usize, p: &Paint, scale: i32) -> Canvas {
    let mut c = Canvas::with_scale(SPARK.0 as u32, SPARK.1 as u32, scale);
    let r = Rect::new(0, 0, SPARK.0, SPARK.1);
    let Some(d) = t.perf.devices.get(i) else {
        return c;
    };
    let lines: Vec<History> = match (&d.key, t.perf.hist.get(&d.key)) {
        (Key::Cpu, _) => vec![t.cpu.clone()],
        (Key::Memory, _) => vec![t.mem.clone()],
        (_, Some(Hist::Disk { active, .. })) => vec![active.clone()],
        (_, Some(Hist::Net { down, up })) => {
            let s = nice_scale(down.peak().max(up.peak()), NET_FLOOR);
            vec![down.scaled(s), up.scaled(s)]
        }
        (_, Some(Hist::Gpu { busy, .. })) => vec![busy.clone()],
        (_, Some(Hist::Sensors { hottest })) => vec![hottest.clone()],
        _ => vec![History::new(HISTORY)],
    };
    let refs: Vec<&History> = lines.iter().collect();
    perfgraph::draw(&mut c, p, r, &refs);
    c
}

/// The picked disk's partitions as usage rows: the name and file system, the mount points and
/// share in use, and the used and whole sizes.
fn parts_shown(t: &TaskMgr) -> Vec<Row> {
    match t.perf.selected() {
        Key::Disk(name) => (t.snap.devices.disks.iter())
            .find(|d| &d.disk.name == name)
            .map_or_else(Vec::new, |d| d.parts.iter().map(part_lines).collect()),
        _ => Vec::new(),
    }
}

fn part_lines(r: &PartReading) -> Row {
    let p = &r.part;
    let mounts = match p.mounts.as_slice() {
        [] => tr!("part-not-mounted"),
        m => m.join(", "),
    };
    let fill = (r.usage)
        .filter(|&(_, t)| t > 0)
        .map(|(u, t)| u as f64 / t as f64);
    Row {
        name: format!("/dev/{}", p.name),
        aside: p.fs.clone().unwrap_or_default(),
        lines: mounts,
        share: fill.map_or_else(String::new, pct),
        used: r.usage.map_or_else(String::new, |(u, _)| bytes_text(u)),
        total: bytes_text(r.usage.map_or(p.bytes, |(_, t)| t)),
        fill,
    }
}

pub fn draw(t: &TaskMgr, c: &mut Canvas, ctx: &Ctx, lay: &Layout, p: &Paint) {
    let px = ctx.theme.fonts.size_px;
    let cm = ctx.theme.controls();
    let tl = tilelist::layout(&t.perf.list, lay.list, &cm);
    let cs = &ctx.theme.colors;
    tilelist::draw(c, &ctx.text, p, &t.perf.list, &tl, px, |c, r, i, sel| {
        let Some(d) = t.perf.devices.get(i) else {
            return;
        };
        let art = spark(t, i, p, c.scale());
        let tile = Tile {
            icon: Some(&art),
            title: &d.title,
            tag: "",
            detail: &d.detail,
            caption: &d.figure,
            greyed: d.greyed,
        };
        tilelist::draw_tile(c, &ctx.text, p, r, &tile, sel, px, tl.text);
    });
    if let Some(r) = lay.sensors
        && !t.perf.sensors.view.rows.is_empty()
    {
        c.fill_rect(r, cs.window);
        t.perf.sensors.draw(c, r, ctx);
    }
    let shown = shown(t);
    let per_core = lay.pane == Pane::Cpu && t.per_core && !t.cores.is_empty();
    for (ri, (row, a)) in lay.rows.iter().zip(&shown.art).enumerate() {
        if let (Some(m), Some((f, v))) = (row.meter, &a.meter) {
            perfgraph::draw_meter(c, &ctx.text, p, m.inside, *f, v, px);
        }
        for (gi, (g, lines)) in row.graphs.iter().zip(&a.graphs).enumerate() {
            if per_core && (ri, gi) == (0, 0) {
                for (h, r) in t.cores.iter().zip(core_rects(g.inside, t.cores.len())) {
                    perfgraph::draw(c, p, r, &[h]);
                }
                continue;
            }
            let refs: Vec<&History> = lines.iter().collect();
            perfgraph::draw(c, p, g.inside, &refs);
        }
    }
    if let Some(col) = &lay.column {
        let parts = parts_shown(t);
        c.with_clip(col.view.clip, |c| {
            usagelist::draw(c, &ctx.text, p, &parts, &lay.parts, px);
        });
        t.perf.figs.draw(c, p, &col.frame, &col.view);
        if t.keys == Stop::Pane && t.pane_part(lay) == Some(PanePart::Figures(*col)) {
            widgets::draw_focus_ring(c, p, col.view.clip, ctx.theme.colors.window_text);
        }
    }
}

/// The figures column's scroll view node, while it scrolls: the form's figures and the
/// partitions go under it. It is named, and focusable whenever it is the pane's keyboard stop
/// (no sensors list shows), whether or not the keys are there. It offers Focus alone: the tree
/// drops an action aimed at a scroll view, so a reader's click would do nothing.
pub fn column_access(t: &TaskMgr, tree: &mut Tree, lay: &Layout) -> Option<NodeId> {
    let col = lay.column.filter(|c| c.view.bar.is_some())?;
    let id = (t.perf.figs).access(&col.frame, &col.view, tree, ROOT, "figures");
    if let Some(n) = tree.get_mut(id) {
        n.set_label(tr!("figures-column"));
        if t.pane_part(lay) == Some(PanePart::Figures(col)) {
            n.add_action(access::accesskit::Action::Focus);
        }
    }
    Some(id)
}

/// The page's access nodes; returns the sidebar's focused node and the sensors list's, when it
/// shows.
pub fn access(
    t: &TaskMgr,
    tree: &mut Tree,
    ctx: &Ctx,
    lay: &Layout,
    view: Option<NodeId>,
) -> (NodeId, Option<NodeId>) {
    let parent = view.unwrap_or(ROOT);
    let cm = ctx.theme.controls();
    let tl = tilelist::layout(&t.perf.list, lay.list, &cm);
    let focus = tilelist::access(
        &t.perf.list,
        &tl,
        |i| {
            (t.perf.devices.get(i)).map_or_else(Default::default, |d| {
                let about = match d.detail.as_str() {
                    "" => d.figure.clone(),
                    detail => tr!(
                        "tile-description",
                        detail = detail,
                        figure = d.figure.as_str()
                    ),
                };
                (d.title.clone(), about)
            })
        },
        tree,
        ROOT,
        "devices",
        &tr!("list-devices"),
    );
    let sp = spec(lay.pane);
    let shown = shown(t);
    for ((rs, row), a) in sp.rows.iter().zip(&lay.rows).zip(&shown.art) {
        let value = a
            .meter
            .as_ref()
            .map_or_else(String::new, |(_, v)| v.clone());
        if let (Some((_, title)), Some(m), Some((_, v))) = (rs.meter, row.meter, &a.meter) {
            perfgraph::access(tree, ROOT, m.inside, &title(), v);
        }
        for ((id, title), g) in rs.graphs.iter().zip(&row.graphs) {
            let title = (shown.values.iter())
                .find(|(i, _)| i == id)
                .map_or_else(title, |(_, v)| v.clone());
            perfgraph::access(tree, ROOT, g.inside, &title, &value);
        }
    }
    let from = tree.pushed();
    let names = parts_shown(t).into_iter().map(|l| usagelist::Names {
        title: tr!("part-access-name", name = l.name, fs = l.aside),
        sizes: match l.fill {
            Some(_) => tr!(
                "part-access-usage",
                used = l.used,
                total = l.total,
                share = l.share
            ),
            None => tr!("part-access-size", total = l.total),
        },
        lines: l.lines,
    });
    usagelist::access(tree, parent, "partition", &lay.parts, names);
    if let Some(col) = &lay.column {
        tree.clip(from, col.view.clip);
    }
    let mut sensors = None;
    if let Some(r) = lay.sensors
        && !t.perf.sensors.view.rows.is_empty()
    {
        let l = t.perf.sensors.layout(r, ctx);
        sensors = Some(
            t.perf
                .sensors
                .view
                .access(&l, tree, ROOT, "sensors", &tr!("list-sensors")),
        );
    }
    (focus, sensors)
}

impl TaskMgr {
    /// A press on the Performance page's list, sensors or CPU graph; None leaves it to the form.
    pub(crate) fn perf_press(
        &mut self,
        at: Click,
        button: u32,
        lay: &Layout,
        ctx: &Ctx,
    ) -> Option<Reply> {
        let (x, y) = (at.x, at.y);
        let cm = ctx.theme.controls();
        if lay.list.contains(x, y) {
            if button != BTN_LEFT {
                return Some(Reply::none());
            }
            self.focus(Stop::List);
            return Some(match self.perf.list.press(lay.list, at, &cm) {
                tilelist::Press::None => Reply::none(),
                _ => Reply::redraw(),
            });
        }
        if let Some(r) = lay.sensors
            && r.contains(x, y)
            && !self.perf.sensors.view.rows.is_empty()
        {
            self.focus(Stop::Pane);
            self.perf.sensors.press(at, button, r, ctx);
            return Some(Reply::redraw());
        }
        if let Some(col) = &lay.column
            && let Some(hit) = (self.perf.figs).hit(&col.frame, &col.view, cm.thumb_min, x, y)
        {
            if button == BTN_LEFT {
                self.perf.figs.press(&col.frame, hit);
            }
            return Some(Reply::redraw());
        }
        if button == BTN_RIGHT
            && let Some(g) = cpu_graph(lay)
            && g.contains(x, y)
        {
            return Some(self.open_history_menu(x, y, ctx, false));
        }
        None
    }

    pub(crate) fn perf_motion(&mut self, x: i32, y: i32, lay: &Layout, ctx: &Ctx) -> bool {
        let cm = ctx.theme.controls();
        let drag = self.perf.list.drag(lay.list, y, &cm);
        let bar = self.perf.list.hover(lay.list, x, y, &cm);
        let sensors = match lay.sensors {
            Some(r) => self.perf.sensors.motion(x, y, r, ctx),
            None => false,
        };
        let figs = lay.column.is_some_and(|col| {
            let thumb_min = cm.thumb_min;
            if let Some(by) = (self.perf.figs).drag(&col.frame, &col.view, thumb_min, x, y) {
                return by != (0, 0);
            }
            let hit = (self.perf.figs).hit(&col.frame, &col.view, thumb_min, x, y);
            self.perf.figs.motion(hit)
        });
        drag || bar || sensors || figs
    }

    /// A key on the Performance page: on the sidebar the arrows and type-ahead by title pick a
    /// device, on the pane they move the sensors list or scroll the figures; the Menu key or
    /// Shift+F10 opens the CPU history graph's menu while its pane shows and the sidebar or the pane
    /// holds the keyboard.
    pub(crate) fn perf_key(
        &mut self,
        k: &KeyInput,
        lay: &Layout,
        holder: Stop,
        ctx: &Ctx,
    ) -> Option<Reply> {
        let menu = k.sym == keysym::MENU || (k.sym == keysym::F10 && k.mods.shift);
        if menu && matches!(holder, Stop::List | Stop::Pane) {
            let g = cpu_graph(lay)?;
            return Some(self.open_history_menu(g.x + 20, g.y + 20, ctx, true));
        }
        if k.mods.alt || k.mods.ctrl {
            return None;
        }
        match holder {
            Stop::List => {
                let key = repriseapp::keys::dialog_key(k)?;
                let nav = matches!(
                    key,
                    form::Key::Up
                        | form::Key::Down
                        | form::Key::Home
                        | form::Key::End
                        | form::Key::PageUp
                        | form::Key::PageDown
                );
                let ring = nav && !self.perf.list.focus_ring;
                self.perf.list.focus_ring |= nav;
                let moved = self.perf.list.key(&key, lay.list, &ctx.theme.controls());
                (moved || ring).then(Reply::redraw)
            }
            Stop::Pane => match self.pane_part(lay)? {
                PanePart::Sensors(r) => self.perf.sensors.key(k, r, ctx).map(crate::redraw),
                PanePart::Figures(col) => {
                    let page = col.view.clip.height;
                    let top = self.perf.figs.offset().1;
                    let to = match k.sym {
                        keysym::UP | keysym::KP_UP => top - LINE_H,
                        keysym::DOWN | keysym::KP_DOWN => top + LINE_H,
                        keysym::PAGE_UP | keysym::KP_PAGE_UP => top - page,
                        keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => top + page,
                        keysym::HOME | keysym::KP_HOME => 0,
                        keysym::END | keysym::KP_END => i32::MAX,
                        _ => return None,
                    };
                    let moved = self.perf.figs.scroll_to(&col.frame, to) != 0;
                    Some(crate::redraw(moved))
                }
            },
            Stop::Strip | Stop::Form => None,
        }
    }

    pub(crate) fn perf_wheel(
        &mut self,
        rows: i32,
        x: i32,
        y: i32,
        lay: &Layout,
        ctx: &Ctx,
    ) -> bool {
        if lay.list.contains(x, y) {
            return self.perf.list.scroll(rows, lay.list, ctx.theme.text);
        }
        if let Some(col) = &lay.column
            && col
                .view
                .clip
                .union(&col.view.bar.unwrap_or(col.view.clip))
                .contains(x, y)
        {
            return self.perf.figs.wheel(&col.frame, rows) != (0, 0);
        }
        match lay.sensors {
            Some(r) if r.contains(x, y) => self.perf.sensors.wheel(rows, r, ctx),
            _ => false,
        }
    }

    pub(crate) fn perf_leave(&mut self, ctx: &Ctx) -> bool {
        let list = self.perf.list.leave() | self.perf.figs.leave();
        self.perf.sensors.leave(ctx) || list
    }
}

#[cfg(test)]
#[path = "perf_tests.rs"]
mod tests;
