use std::path::PathBuf;

use super::*;
use crate::devices::{
    self, DiskRates, DiskReading, GpuReading, NetReading, PartReading, disk, gpu, net, parts,
};
use crate::focus::Stop;
use crate::tests::{
    centre, click, ctx, fnv, focused, key, loaded, open, pins, shift_tab, snapshot, themed_ctx,
    typed,
};
use crate::{Page, pages};
use repriseapp::{App, Event, Extended, MAIN, PointerInput};
use reprisefs::netspeed::{Counters, Rate};
use reprisekit::access::accesskit::{Action, Role};
use reprisekit::controls::form;
use reprisekit::interface::Interface;
use reprisekit::theme::Theme;

fn chip(name: &str, readings: &[(&str, hwmon::Unit, f64)]) -> hwmon::Chip {
    hwmon::Chip {
        name: name.into(),
        device: None,
        asleep: false,
        readings: (readings.iter())
            .map(|(label, unit, value)| hwmon::Reading {
                unit: *unit,
                label: (*label).into(),
                value: *value,
            })
            .collect(),
    }
}

fn card(card: &str, driver: &str, name: &str) -> gpu::Card {
    gpu::Card {
        card: card.into(),
        dev: PathBuf::from("/sys/devices/pci0000:00").join(card),
        pci: Some("0000:07:00.0".into()),
        driver: driver.into(),
        name: name.into(),
    }
}

/// A machine with one disk, one adapter, an AMD GPU, a virtio GPU and three sensor chips;
/// `k` moves its rates and loads from sample to sample.
fn readings(k: f64) -> devices::Readings {
    use hwmon::Unit::*;
    devices::Readings {
        cpu_name: "Test CPU 9000".into(),
        cpu: devices::cpu::Layout {
            sockets: 1,
            cores: 8,
            logical: 16,
            virtualization: Some("AMD-V"),
            guest: false,
            caches: [Some(512 << 10), Some(8 << 20), Some(16 << 20)],
            base_khz: Some(3_800_000),
            driver: Some("amd-pstate-epp".into()),
        },
        cpu_live: devices::cpu::Live {
            khz: Some(3_140_000),
            governor: Some("powersave".into()),
            energy_preference: Some("balance_performance".into()),
            watts: Some(6.09),
            uptime_secs: Some(90_000 + 3974),
        },
        modules: devices::mem::Modules {
            speed: Some(5600),
            slots: Some((2, 2)),
            form_factor: Some("SODIMM".into()),
            kind: Some("DDR5".into()),
        },
        cpu_temp: Some(62.0),
        cpu_fan: None,
        disks: vec![DiskReading {
            disk: disk::Disk {
                name: "nvme0n1".into(),
                model: "Disk Model".into(),
                bytes: 1 << 40,
                kind: disk::Kind::Nvme,
                serial: Some("SN0001".into()),
                wwn: Some("eui.ace42e0001".into()),
                link: Some(disk::Link::Pcie {
                    now: (4, 2),
                    max: Some((4, 4)),
                }),
                bottleneck: Some(disk::Bottleneck::Lanes { now: 2, of: 4 }),
            },
            rates: Some(DiskRates {
                active: 0.5 * k,
                read: (2_097_152.0 * k) as u64,
                write: (300_000.0 * (1.0 - k)) as u64,
                response_ms: Some(0.4),
            }),
            read_total: 3 << 30,
            written_total: 5 << 30,
            parts: vec![
                PartReading {
                    part: parts::Partition {
                        name: "nvme0n1p1".into(),
                        bytes: 4 << 30,
                        fs: Some("vfat".into()),
                        mounts: vec!["/boot".into()],
                    },
                    usage: Some((447 << 20, 4 << 30)),
                },
                PartReading {
                    part: parts::Partition {
                        name: "nvme0n1p2".into(),
                        bytes: (1 << 40) - (4 << 30),
                        fs: Some("btrfs".into()),
                        mounts: vec!["/".into(), "/home".into(), "/srv".into()],
                    },
                    usage: Some((498 << 30, (1 << 40) - (4 << 30))),
                },
                PartReading {
                    part: parts::Partition {
                        name: "nvme0n1p3".into(),
                        bytes: 64 << 30,
                        fs: Some("LVM2_member".into()),
                        mounts: vec![
                            "/var/lib/containers/storage".into(),
                            "/var/log".into(),
                            "/opt/build cache".into(),
                        ],
                    },
                    usage: Some((40 << 30, 60 << 30)),
                },
                PartReading {
                    part: parts::Partition {
                        name: "nvme0n1p4".into(),
                        bytes: 8 << 30,
                        fs: None,
                        mounts: Vec::new(),
                    },
                    usage: None,
                },
            ],
            system: true,
            temp: Some(32.0),
        }],
        nets: vec![
            NetReading {
                adapter: net::Adapter {
                    name: "enp4s0".into(),
                    kind: net::Kind::Ethernet,
                    physical: true,
                },
                rate: Some(Rate {
                    down: (2000.0 * k) as u64,
                    up: 10,
                }),
                total: Counters {
                    rx: 3_000_000,
                    tx: 10_000,
                },
                up: true,
                speed: Some(2500),
                hw_address: Some("84:47:09:80:49:1E".into()),
                addresses: net::Addresses {
                    v4: Some("192.168.1.20".parse().unwrap()),
                    v6: Some("2001:db8:85a3:4021:65f7:5b87:7617:f336".parse().unwrap()),
                },
            },
            NetReading {
                adapter: net::Adapter {
                    name: "wlan0".into(),
                    kind: net::Kind::WiFi,
                    physical: true,
                },
                rate: None,
                total: Counters::default(),
                up: false,
                speed: None,
                hw_address: Some("3C:22:FB:00:00:01".into()),
                addresses: net::Addresses::default(),
            },
        ],
        gpus: vec![
            GpuReading {
                card: card("card1", "amdgpu", "AMD/ATI Test GPU"),
                busy: Some(0.4 * k),
                source: devices::Source::Device,
                vram: Some((1 << 30, 4 << 30)),
                temp: Some(52.0),
                fan: None,
                asleep: false,
                extra: gpu::Extra {
                    core_mhz: Some(800),
                    mem_mhz: Some(2800),
                    watts: Some(6.0),
                    shared: Some((138 << 20, 12 << 30)),
                    video: None,
                    link: Some((4, 16)),
                },
            },
            GpuReading {
                card: card("card2", "virtio_gpu", "Red Hat Virtio 1.0 GPU"),
                busy: None,
                source: devices::Source::None,
                vram: None,
                temp: None,
                fan: None,
                asleep: false,
                extra: gpu::Extra::default(),
            },
        ],
        sensors: vec![
            chip("k10temp", &[("Tctl", Celsius, 62.0)]),
            chip(
                "amdgpu",
                &[
                    ("edge", Celsius, 52.0),
                    ("vddgfx", Volts, 1.218),
                    ("PPT", Watts, 6.5),
                ],
            ),
            chip("thinkpad", &[("fan1", Rpm, 2950.0)]),
        ],
        proc_gpu: Default::default(),
        proc_gpu_mem: Default::default(),
    }
}

fn with_devices(k: f64) -> Snapshot {
    Snapshot {
        devices: readings(k),
        ..snapshot()
    }
}

fn perf_mgr(ctx: &mut Ctx) -> TaskMgr {
    let mut t = loaded(ctx);
    for i in 0..30 {
        let k = 0.5 + (f64::from(i) * 0.4).sin() * 0.5;
        let mut s = with_devices(k);
        s.cpu = Some(0.4 + (f64::from(i) * 0.3).sin() * 0.3);
        t.take(s, ctx);
    }
    open(&mut t, ctx, Page::Performance);
    t
}

fn text(t: &TaskMgr, id: &str) -> String {
    match t.form.item(id).map(|i| &i.control) {
        Some(form::Control::Label { text, .. }) => text.clone(),
        Some(form::Control::Lines(lines)) => lines.join(" "),
        other => panic!("{id}: {other:?}"),
    }
}

fn pick(t: &mut TaskMgr, k: &Key) {
    let i = t.perf.devices.iter().position(|d| &d.key == k).unwrap();
    t.perf.list.select_row(Some(i));
}

#[test]
fn the_device_list_holds_each_device_with_its_figure() {
    let rows = devices(&with_devices(1.0));
    let got: Vec<(&str, &str, &str, bool)> = (rows.iter())
        .map(|d| {
            (
                d.title.as_str(),
                d.detail.as_str(),
                d.figure.as_str(),
                d.greyed,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("CPU", "Test CPU 9000", "25%  62 \u{b0}C", false),
            ("Memory", "8.0 GB DDR5", "2.0 GB (25%)", false),
            ("Disk 0 (nvme0n1)", "Disk Model", "50%  32 \u{b0}C", false),
            (
                "Ethernet (enp4s0)",
                "Send: 10 B/s",
                "Receive: 2.0 KB/s",
                false
            ),
            ("Wi-Fi (wlan0)", "", "Unavailable", true),
            ("GPU 0", "AMD/ATI Test GPU", "40%  52 \u{b0}C", false),
            ("GPU 1", "Red Hat Virtio 1.0 GPU", "No usage data", false),
            ("Sensors", "", "62 \u{b0}C", false),
        ]
    );
    let bare = devices(&Snapshot::default());
    let keys: Vec<&Key> = bare.iter().map(|d| &d.key).collect();
    assert_eq!(keys, [&Key::Cpu, &Key::Memory, &Key::Sensors]);
    assert_eq!(bare[2].figure, "None");
}

#[test]
fn the_picked_device_stays_picked_across_samples_and_falls_back_to_the_cpu() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    assert_eq!(t.perf.selected(), &Key::Cpu);
    let net = Key::Net("enp4s0".into());
    pick(&mut t, &net);
    t.take(with_devices(0.3), &mut ctx);
    assert_eq!(t.perf.selected(), &net);
    let mut gone = with_devices(0.3);
    gone.devices.nets.clear();
    t.take(gone, &mut ctx);
    assert_eq!(t.perf.selected(), &Key::Cpu);
    assert!(!t.perf.hist.contains_key(&net), "its history goes with it");
}

#[test]
fn a_click_on_a_row_picks_its_device_and_the_arrows_move_down_the_list() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    let lay = pages::layout(&t, &ctx).perf.unwrap();
    let tl = tilelist::layout(&t.perf.list, lay.list, &ctx.theme.controls());
    t.take(with_devices(1.0), &mut ctx);
    click(&mut t, &mut ctx, centre(tl.slots[2].rect));
    assert_eq!(t.perf.selected(), &Key::Disk("nvme0n1".into()));
    pages::follow_form(&mut t, &ctx);
    assert_eq!(text(&t, "disk_active"), "50%");
    assert_eq!(text(&t, "disk_size"), "1.0 TB");
    let title = match t.form.item("disk_read_history").map(|i| &i.control) {
        Some(form::Control::Group { title, .. }) => title.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        title, "Read (scale 5.0 MB/s)",
        "the scale over the history's peak"
    );
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(t.perf.selected(), &Key::Net("enp4s0".into()));
    pages::follow_form(&mut t, &ctx);
    assert_eq!(text(&t, "net_kind"), "Ethernet");
}

#[test]
fn tab_leaves_the_sidebar_for_the_pane_and_the_tab_strip_and_shift_tab_comes_back() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Sensors);
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(t.perf.selected(), &Key::Sensors, "Sensors is the last row");
    assert!(t.perf.list.focus_ring, "the arrows ring the row");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.keys, Stop::Pane, "Tab goes to the sensors list");
    assert!(!t.perf.list.focus_ring);
    assert!(t.perf.sensors.view.focus_ring);
    let row = t.perf.sensors.view.selection.focus;
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_ne!(
        t.perf.sensors.view.selection.focus, row,
        "Down moves in the sensors"
    );
    assert_eq!(t.perf.selected(), &Key::Sensors, "and not in the sidebar");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(t.tabs.focused, "then the tab strip");
    assert!(!t.perf.sensors.view.focus_ring);
    assert_eq!(
        focused(&mut t, &ctx),
        (Role::Tab, Some("Performance".into()))
    );
    t.event(MAIN, key(keysym::RIGHT), &mut ctx);
    assert_eq!(t.page(), Page::Networking, "Right turns the page");
    t.event(MAIN, key(keysym::LEFT), &mut ctx);
    assert_eq!(t.page(), Page::Performance);
    assert!(t.tabs.focused, "the strip keeps the keyboard");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(!t.tabs.focused);
    assert_eq!(t.keys, Stop::List, "round to the sidebar");
    assert!(t.perf.list.focus_ring);
    let (role, _) = focused(&mut t, &ctx);
    assert!(
        matches!(role, Role::ListBox | Role::ListBoxOption),
        "the reader is on the sidebar: {role:?}"
    );
    t.event(MAIN, shift_tab(), &mut ctx);
    assert!(t.tabs.focused, "Shift+Tab steps back to the strip");
    t.event(MAIN, shift_tab(), &mut ctx);
    assert_eq!(t.keys, Stop::Pane, "and on back to the pane");
    t.event(MAIN, shift_tab(), &mut ctx);
    assert_eq!(t.keys, Stop::List);
}

#[test]
fn the_figures_take_the_keyboard_while_they_scroll_and_the_keys_scroll_them() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    let disk = Key::Disk("nvme0n1".into());
    pick(&mut t, &disk);
    pages::follow_form(&mut t, &ctx);
    let col = pages::layout(&t, &ctx).perf.unwrap().column.unwrap();
    assert!(col.view.bar.is_some(), "the Disk pane's figures scroll");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.keys, Stop::Pane);
    let mut tree = Tree::window("Task Manager", ctx.size);
    Extended::access(&mut t, MAIN, &mut tree, &ctx);
    let n = tree.get(tree.focus()).unwrap();
    assert_eq!(
        (n.role(), n.label()),
        (Role::ScrollView, Some("Figures")),
        "a reader names the figures on Tab"
    );
    assert!(n.supports_action(Action::Focus), "they take the focus");
    assert!(
        !n.supports_action(Action::Click),
        "no click: the tree drops one aimed at a scroll view"
    );
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(t.perf.figs.offset().1, LINE_H, "Down scrolls a line");
    assert_eq!(t.perf.selected(), &disk, "the sidebar stays");
    t.event(MAIN, key(keysym::END), &mut ctx);
    assert_eq!(
        t.perf.figs.offset().1,
        col.frame.range().1,
        "End scrolls to the end"
    );
    t.event(MAIN, key(keysym::HOME), &mut ctx);
    assert_eq!(t.perf.figs.offset().1, 0);
}

#[test]
fn figures_that_stop_scrolling_hand_the_keyboard_to_the_sidebar_for_good() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Disk("nvme0n1".into()));
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.keys, Stop::Pane);
    let small = ctx.size;
    ctx.size = (1600, 1200);
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    let col = pages::layout(&t, &ctx).perf.unwrap().column.unwrap();
    assert!(col.view.bar.is_none(), "the figures fit");
    assert_eq!(t.keys, Stop::List);
    assert!(t.perf.list.focus_ring, "the sidebar rings its row");
    ctx.size = small;
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(
        t.keys,
        Stop::List,
        "scrolling figures take no keyboard back"
    );
}

#[test]
fn letters_typed_on_the_device_list_pick_a_device_by_its_title() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    for c in "gg".chars() {
        t.event(MAIN, typed(c), &mut ctx);
    }
    assert_eq!(
        t.perf.selected(),
        &Key::Gpu("card2".into()),
        "g again steps to GPU 1"
    );
    t.perf.list.typed = Default::default();
    for c in "eth".chars() {
        t.event(MAIN, typed(c), &mut ctx);
    }
    assert_eq!(t.perf.selected(), &Key::Net("enp4s0".into()));
}

#[test]
fn rate_graphs_scale_to_a_round_figure_over_their_peak() {
    assert_eq!(nice_scale(0.0, 1e6), 1e6);
    assert_eq!(nice_scale(1.3e6, 1e6), 2e6);
    assert_eq!(nice_scale(2e6, 1e6), 2e6);
    assert_eq!(nice_scale(5.1e7, 1e6), 1e8);
    assert_eq!(bytes_text(512 << 20), "512 MB");
    assert_eq!(bytes_text(3 << 29), "1.5 GB");
    assert_eq!(bytes_text(1 << 40), "1.0 TB");
}

#[test]
fn the_gpu_pane_says_where_its_usage_comes_from() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Gpu("card2".into()));
    pages::follow_form(&mut t, &ctx);
    assert_eq!(text(&t, "note"), "No usage data.");
    assert_eq!(text(&t, "heading"), "Red Hat Virtio 1.0 GPU (virtio_gpu)");
    assert_eq!(text(&t, "gpu_busy"), "-");
    let mut s = with_devices(1.0);
    s.devices.gpus[1].busy = Some(0.1);
    s.devices.gpus[1].source = devices::Source::OwnProcesses;
    t.take(s, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(text(&t, "note"), "Usage counts only your own processes.");
    pick(&mut t, &Key::Gpu("card1".into()));
    pages::follow_form(&mut t, &ctx);
    assert_eq!(text(&t, "note"), "");
    assert_eq!(text(&t, "vram_dedicated"), "1.0 GB of 4.0 GB");
    assert_eq!(text(&t, "vram_shared"), "138 MB of 12.0 GB");
    assert_eq!(text(&t, "gpu_core"), "800 MHz");
    assert_eq!(text(&t, "gpu_mem_clock"), "2.80 GHz");
    assert_eq!(text(&t, "gpu_link"), "PCIe 4.0 x16");
    assert_eq!(text(&t, "gpu_bus"), "0000:07:00.0");
    assert_eq!(text(&t, "gpu_video"), "-", "no video engine reading");
}

#[test]
fn each_pane_shows_its_figures_and_a_dash_where_one_is_missing() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    ctx.size = (1000, 680);
    let want: [(Key, &[(&str, &str)]); 5] = [
        (
            Key::Cpu,
            &[
                ("cpu_speed", "3.14 GHz"),
                ("cpu_base", "3.80 GHz"),
                ("sockets", "1"),
                ("cores", "8"),
                ("logical", "16"),
                ("virt", "AMD-V"),
                ("guest", "No"),
                ("l1", "512 KB"),
                ("l2", "8.0 MB"),
                ("uptime", "1:02:06:14"),
                ("cpu_watts", "6.1 W"),
                ("cpu_governor", "powersave"),
                ("cpu_fan", "-"),
            ],
        ),
        (
            Key::Memory,
            &[
                ("mem_used", "2.0 GB"),
                ("mem_committed", "3.0 GB"),
                ("mem_speed", "5600 MT/s"),
                ("mem_slots", "2 of 2"),
                ("mem_form", "SODIMM"),
                ("swap_free", "2.0 GB"),
            ],
        ),
        (
            Key::Disk("nvme0n1".into()),
            &[
                ("disk_response", "0.4 ms"),
                ("disk_formatted", "1.1 TB"),
                ("disk_system", "Yes"),
                ("disk_type", "NVMe"),
                ("disk_temp", "32 \u{b0}C"),
                ("disk_wwn", "eui.ace42e0001"),
                ("disk_link", "PCIe 4.0 x2 (supports 4.0 x4)"),
                ("disk_link_warn", "Running at x2 of x4"),
            ],
        ),
        (
            Key::Net("enp4s0".into()),
            &[
                ("net_status", "Connected"),
                ("net_speed", "2.5 Gb/s"),
                ("net_mac", "84:47:09:80:49:1E"),
                ("net_v4", "192.168.1.20"),
                ("net_v6", "2001:db8:85a3:4021:65f7:5b87:7617:f336"),
            ],
        ),
        (
            Key::Net("wlan0".into()),
            &[
                ("net_status", "Disconnected"),
                ("net_down", "-"),
                ("net_speed", "-"),
                ("net_v4", "-"),
            ],
        ),
    ];
    for (k, figures) in want {
        pick(&mut t, &k);
        pages::follow_form(&mut t, &ctx);
        for (id, v) in figures {
            assert_eq!(text(&t, id), *v, "{k:?} {id}");
        }
    }
}

#[test]
fn a_disk_without_a_known_link_leaves_the_link_figure_and_its_warning_out() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Disk("nvme0n1".into()));
    pages::follow_form(&mut t, &ctx);
    let ids = [
        "disk_link_label",
        "disk_link",
        "disk_link_warn_icon",
        "disk_link_warn",
    ];
    for id in ids {
        assert!(t.form.item(id).is_some(), "{id} shows");
    }
    let mut s = with_devices(0.5);
    s.devices.disks[0].disk.link = None;
    s.devices.disks[0].disk.bottleneck = None;
    t.take(s, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    for id in ids {
        assert!(t.form.item(id).is_none(), "{id} left out");
    }
    assert_eq!(text(&t, "disk_type"), "NVMe");
    assert_eq!(
        text(&t, "disk_temp"),
        "32 \u{b0}C",
        "the figures under it move up"
    );
}

/// Calls `f` with each device picked at each size, its form followed.
fn each_layout(sizes: &[(i32, i32)], f: impl FnMut((i32, i32), &Key, &Layout, &TaskMgr, &Ctx)) {
    each_layout_in(ctx(), sizes, f);
}

fn each_layout_in(
    mut ctx: Ctx,
    sizes: &[(i32, i32)],
    mut f: impl FnMut((i32, i32), &Key, &Layout, &TaskMgr, &Ctx),
) {
    let mut t = perf_mgr(&mut ctx);
    let keys: Vec<Key> = t.perf.devices.iter().map(|d| d.key.clone()).collect();
    for &size in sizes {
        ctx.size = size;
        for k in &keys {
            pick(&mut t, k);
            pages::follow_form(&mut t, &ctx);
            let lay = pages::layout(&t, &ctx).perf.unwrap();
            f(size, k, &lay, &t, &ctx);
        }
    }
}

#[test]
fn each_pane_fits_its_graphs_and_figure_column_inside_the_page_at_any_size() {
    let wide = (1000, 680);
    each_layout(
        &[pages::CLIENT, pages::MIN, (590, 460), wide],
        |size, k, lay, t, ctx| {
            let pane = k.pane();
            let inner = pages::layout(t, ctx).inner;
            let groups = spec(pane).figures.len() + usize::from(pane == Pane::Disk);
            assert_eq!(lay.figures.len(), groups, "{size:?} {k:?}: every group");
            assert_eq!(lay.beside, size == wide && groups > 0, "{size:?} {k:?}");
            for r in &lay.rows {
                for g in r.graphs.iter().chain(&r.meter) {
                    assert!(
                        g.group.height >= GRAPH_MIN_H,
                        "{size:?} {k:?}: {g:?} tall enough"
                    );
                }
            }
            let mut rects = vec![lay.list, lay.heading];
            for r in &lay.rows {
                rects.extend(r.meter.map(|m| m.group));
                rects.extend(r.graphs.iter().map(|g| g.group));
            }
            rects.extend(lay.column.map(|c| c.frame.inside));
            rects.extend(lay.note);
            rects.extend(lay.sensors);
            for g in &rects[2..] {
                assert!(
                    g.y - 5 > lay.heading.bottom(),
                    "{size:?} {k:?}: a box's caption at {} clears the heading ending at {}",
                    g.y - 5,
                    lay.heading.bottom()
                );
            }
            for (i, a) in rects.iter().enumerate() {
                let inside = inner.contains(a.x, a.y)
                    && a.right() <= inner.right()
                    && a.bottom() <= inner.bottom();
                assert!(inside, "{size:?} {k:?}: {a:?} inside {inner:?}");
                for b in &rects[i + 1..] {
                    assert!(
                        a.intersect(b).is_empty(),
                        "{size:?} {k:?}: {a:?} clear of {b:?}"
                    );
                }
            }
            let Some(col) = lay.column else {
                assert_eq!(groups, 0, "{k:?}: a column for its figures");
                return;
            };
            let clip = col.view.clip;
            let last = lay.figures.last().unwrap().group;
            assert_eq!(
                col.frame.reach.1 - col.frame.inside.y,
                last.bottom() - lay.figures[0].group.y + CAPTION_ROOM,
                "{size:?} {k:?}: the column scrolls to its last group"
            );
            for f in &lay.figures {
                assert!(
                    f.group.x >= clip.x && f.group.right() <= clip.right(),
                    "{size:?} {k:?}: {:?} across the column {clip:?}",
                    f.group
                );
            }
        },
    );
}

#[test]
fn the_figures_column_never_scrolls_across_at_any_size_and_text_size() {
    let sizes: Vec<(i32, i32)> = (0..40)
        .map(|i| (pages::CLIENT.0 - 40 + 3 * i, pages::CLIENT.1 - 60 + 5 * i))
        .collect();
    for (i, text) in [Interface::Classic, Interface::Blue, Interface::Glass]
        .into_iter()
        .flat_map(|i| [100, 125, 150].map(|t| (i, t)))
    {
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i).with_text_size(text));
        each_layout_in(ctx, &sizes, |size, k, lay, _, _| {
            let Some(col) = lay.column else {
                return;
            };
            assert_eq!(
                col.view.hbar, None,
                "{i:?} {size:?} {text}% {k:?}: no bar across"
            );
            for f in &lay.figures {
                assert!(
                    f.group.right() <= col.view.clip.right(),
                    "{i:?} {size:?} {text}% {k:?}: {:?} beside the bar at {}",
                    f.group,
                    col.view.clip.right()
                );
            }
        });
    }
}

#[test]
fn no_figure_label_or_value_is_cut_at_any_size_from_the_smallest_and_at_150_percent_text() {
    for text in [100, 150] {
        no_figure_cut_in(themed_ctx(Theme::default().with_text_size(text)));
    }
}

fn no_figure_cut_in(ctx: Ctx) {
    each_layout_in(
        ctx,
        &[pages::MIN, (590, 460), pages::CLIENT, (1000, 680)],
        |size, k, lay, t, ctx| {
            let size = (size, ctx.theme.text);
            let px = ctx.theme.fonts.size_px;
            let w = |s: &str| ctx.text.measure(s, false, px);
            let fits = |s: &str, r: Rect| {
                let n = reprisekit::text::wrap(&ctx.text, s, r.width, px)
                    .len()
                    .max(1) as i32;
                ctx.theme.text.len(n * LINE_H) <= r.height
            };
            let sp = spec(k.pane());
            for f in &lay.figures {
                let Some((_, _, rows)) = sp.figures.get(f.index) else {
                    continue;
                };
                assert_eq!(f.rows.len(), rows.len(), "{size:?} {k:?}: every figure");
                for at in &f.rows {
                    let (_, _, label) = rows.iter().find(|r| r.0 == at.id).unwrap();
                    let (label, value) = (label(), text(t, at.id));
                    if at.wrapped {
                        assert!(fits(&label, at.label), "{size:?} {k:?}: {label} whole");
                        assert!(fits(&value, at.value), "{size:?} {k:?}: {value} whole");
                    } else {
                        assert!(w(&label) <= at.label.width, "{size:?} {k:?}: {label} whole");
                        assert!(w(&value) <= at.value.width, "{size:?} {k:?}: {value} whole");
                    }
                }
            }
            if let Key::Disk(_) = k {
                let parts = parts_shown(t);
                assert_eq!(lay.parts.len(), 4, "{size:?}: every partition");
                for (l, at) in parts.iter().zip(&lay.parts) {
                    for ((a, ra), (b, rb)) in [
                        ((&l.name, at.name), (&l.aside, at.aside)),
                        ((&l.used, at.used), (&l.total, at.total)),
                    ] {
                        let room = match ra.y == rb.y {
                            true => w(a) + w(b) < ra.width,
                            false => w(a) <= ra.width && w(b) <= rb.width && rb.y > ra.y,
                        };
                        assert!(room, "{size:?}: {a} and {b} whole");
                    }
                    assert!(w(&l.share) <= at.share.width, "{size:?}: {}", l.share);
                    let bare = |s: &str| s.split_whitespace().collect::<String>();
                    let shown: String = at.lines.iter().map(|(_, m)| bare(&m.text)).collect();
                    assert_eq!(shown, bare(&l.lines), "{size:?}: every mount point");
                    for (r, m) in &at.lines {
                        let m = &m.text;
                        assert!(w(m) <= r.width, "{size:?}: {m} whole");
                        assert!(r.right() <= at.share.x, "{size:?}: {m} clear of the share");
                    }
                }
            }
        },
    );
}

#[test]
fn a_figure_that_wrapped_stays_wrapped_until_the_device_or_the_size_changes() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    let governor = |g: &str| {
        let mut s = with_devices(0.5);
        s.devices.cpu_live.governor = Some(g.into());
        s
    };
    let wrapped = |t: &TaskMgr, ctx: &Ctx| {
        let lay = pages::layout(t, ctx).perf.unwrap();
        let sp = spec(Pane::Cpu);
        (lay.figures.iter())
            .filter(|f| f.index < sp.figures.len())
            .flat_map(|f| &f.rows)
            .find(|at| at.id == "cpu_governor")
            .map(|at| at.wrapped)
            .expect("the governor figure")
    };
    let long = "a governor named far too long for its line, longer than the column is wide at any size this test lays the page out at";
    t.take(governor("powersave"), &mut ctx);
    assert!(!wrapped(&t, &ctx));
    t.take(governor(long), &mut ctx);
    assert!(wrapped(&t, &ctx));
    t.take(governor("powersave"), &mut ctx);
    assert!(wrapped(&t, &ctx), "the next, short sample keeps the wrap");
    ctx.size = (1000, 680);
    assert!(!wrapped(&t, &ctx), "another size measures afresh");
    t.take(governor(long), &mut ctx);
    t.take(governor("powersave"), &mut ctx);
    pick(&mut t, &Key::Memory);
    pages::layout(&t, &ctx);
    pick(&mut t, &Key::Cpu);
    assert!(!wrapped(&t, &ctx), "so does another device");
}

#[test]
fn another_interface_at_the_same_text_size_lays_the_page_out_anew_without_a_sample() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Disk("nvme0n1".into()));
    let classic = pages::layout(&t, &ctx).perf.unwrap();
    let blue = reprisekit::interfaces::theme_for(Interface::Blue);
    assert_eq!(blue.fonts.size_px, ctx.theme.fonts.size_px);
    ctx.text = TextRenderer::load(&blue.fonts).into();
    ctx.theme = blue;
    let cached = pages::layout(&t, &ctx).perf.unwrap();
    t.perf.measured.take();
    let fresh = pages::layout(&t, &ctx).perf.unwrap();
    assert_ne!(classic, fresh, "Blue lays the Disk pane out otherwise");
    assert_eq!(cached, fresh, "the switch measures afresh");
}

#[test]
fn the_figures_column_scrolls_under_the_wheel_and_starts_at_the_top_for_another_device() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    let disk = Key::Disk("nvme0n1".into());
    pick(&mut t, &disk);
    pages::follow_form(&mut t, &ctx);
    let lay = pages::layout(&t, &ctx).perf.unwrap();
    let col = lay.column.unwrap();
    assert!(
        col.view.bar.is_some(),
        "the Disk pane scrolls at the opening size"
    );
    let group = |t: &TaskMgr| t.form.item("activity").unwrap().rect;
    let before = group(&t);
    let (x, y) = centre(col.view.clip);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Scroll { rows: 3, x, y }),
        &mut ctx,
    );
    pages::follow_form(&mut t, &ctx);
    let down = t.perf.figs.offset().1;
    assert!(down > 0, "the wheel scrolls the column");
    assert_eq!(group(&t).y, before.y - down, "its groups move up with it");
    let moved = pages::layout(&t, &ctx).perf.unwrap();
    assert_eq!(moved.parts[0].name.y, lay.parts[0].name.y - down);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Scroll { rows: 99, x, y }),
        &mut ctx,
    );
    pages::follow_form(&mut t, &ctx);
    let end = pages::layout(&t, &ctx).perf.unwrap();
    let last = end.figures.last().unwrap().group;
    assert_eq!(
        last.bottom(),
        end.column.unwrap().view.clip.bottom(),
        "down to its end"
    );
    pick(&mut t, &Key::Cpu);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(
        t.perf.figs.offset(),
        (0, 0),
        "another device starts at the top"
    );
}

#[test]
fn dragging_the_figures_thumb_scrolls_the_column_and_the_release_lets_go() {
    let mut ctx = ctx();
    let mut t = perf_mgr(&mut ctx);
    pick(&mut t, &Key::Disk("nvme0n1".into()));
    pages::follow_form(&mut t, &ctx);
    let col = pages::layout(&t, &ctx).perf.unwrap().column.unwrap();
    let bar = col.view.bar.expect("the Disk pane's figures scroll");
    let thumb_min = ctx.theme.controls().thumb_min;
    let thumb = t
        .perf
        .figs
        .bar_parts(&col.frame, bar, thumb_min)
        .thumb
        .unwrap();
    let (x, y) = centre(thumb);
    let mods = repriseapp::Mods::default();
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods,
    };
    t.event(MAIN, Event::Pointer(press), &mut ctx);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x, y: y + 20 }),
        &mut ctx,
    );
    let down = t.perf.figs.offset().1;
    assert!(down > 0, "the thumb drags the column down");
    let release = PointerInput::Release {
        x,
        y: y + 20,
        button: BTN_LEFT,
        mods,
    };
    t.event(MAIN, Event::Pointer(release), &mut ctx);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x, y: y + 60 }),
        &mut ctx,
    );
    assert_eq!(t.perf.figs.offset().1, down, "the released thumb stays");
}

#[test]
fn every_meter_and_graph_stays_put_while_the_figures_scroll() {
    for p in [Pane::Cpu, Pane::Memory, Pane::Disk, Pane::Net, Pane::Gpu] {
        for rs in spec(p).rows {
            let ids = rs
                .meter
                .iter()
                .map(|m| m.0)
                .chain(rs.graphs.iter().map(|g| g.0));
            for id in ids {
                assert!(FIXED.contains(&id), "{p:?}: {id}");
            }
        }
    }
}

#[test]
fn the_panes_are_pinned_in_every_interface_at_1_and_2() {
    reprisekit::pins::fonts();
    let keys = [
        Key::Cpu,
        Key::Memory,
        Key::Disk("nvme0n1".into()),
        Key::Net("enp4s0".into()),
        Key::Net("wlan0".into()),
        Key::Gpu("card1".into()),
        Key::Gpu("card2".into()),
        Key::Sensors,
    ];
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = perf_mgr(&mut ctx);
        for k in &keys {
            pick(&mut t, k);
            for d in [1, 2] {
                t.follow_scale(MAIN, d, &mut ctx);
                let (w, h) = ctx.size;
                let mut c = Canvas::with_scale(w as u32, h as u32, d);
                ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                got.push((format!("{i:?} {k:?} @{d}"), fnv(&c)));
            }
        }
        t.per_core = true;
        pick(&mut t, &Key::Cpu);
        let (w, h) = ctx.size;
        let mut c = Canvas::with_scale(w as u32, h as u32, 1);
        t.draw(MAIN, &mut c, &ctx);
        got.push((format!("{i:?} per core @1"), fnv(&c)));
    }
    let mut ctx = themed_ctx(Theme::default().with_text_size(125));
    let mut t = perf_mgr(&mut ctx);
    for size in [pages::CLIENT, (720, 500)] {
        ctx.size = size;
        for k in [Key::Cpu, Key::Memory] {
            pick(&mut t, &k);
            pages::follow_form(&mut t, &ctx);
            for d in [1, 2] {
                t.follow_scale(MAIN, d, &mut ctx);
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                got.push((format!("Classic {k:?} {size:?} 125% text @{d}"), fnv(&c)));
            }
        }
    }
    pins("perf", &got);
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_panes() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = perf_mgr(&mut ctx);
        for k in t
            .perf
            .devices
            .iter()
            .map(|d| d.key.clone())
            .collect::<Vec<_>>()
        {
            pick(&mut t, &k);
            for (size, wide) in [(pages::CLIENT, ""), ((1000, 680), "-wide")] {
                ctx.size = size;
                let (w, h) = size;
                for d in [1, 2] {
                    let mut c = Canvas::with_scale(w as u32, h as u32, d);
                    ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                    let name = format!("{k:?}").replace(['(', ')', '"'], "");
                    reprisekit::raster::write_preview(
                        &c,
                        &format!("taskmgr-perf-{i:?}-{name}{wide}@{d}.png"),
                    );
                }
            }
            ctx.size = pages::CLIENT;
        }
    }
}

#[test]
fn unit_text_keeps_its_digits_and_never_groups_thousands() {
    assert_eq!(khz_text(800_000), "800 MHz");
    assert_eq!(khz_text(3_141_593), "3.14 GHz");
    assert_eq!(khz_text(4_000_000), "4.00 GHz");
    assert_eq!(link_text(100), "100 Mb/s");
    assert_eq!(link_text(1000), "1 Gb/s");
    assert_eq!(link_text(2500), "2.5 Gb/s");
    assert_eq!(link_text(10_000), "10 Gb/s");
    assert_eq!(transfers_text(5600), "5600 MT/s");
    assert_eq!(ms_text(0.44), "0.4 ms");
    assert_eq!(ms_text(12.0), "12.0 ms");
    assert_eq!(uptime_text(0), "0:00:00:00");
    assert_eq!(
        uptime_text(1234 * 86400 + 3 * 3600 + 4 * 60 + 5),
        "1234:03:04:05"
    );
    assert_eq!(mem_text(900 * 1024), "900 MB");
    assert_eq!(mem_text(1500 * 1024 * 1024), "1500.0 GB");
}

#[test]
fn a_partition_whose_file_system_has_no_size_shows_no_share_and_greys_its_bar() {
    let row = part_lines(&PartReading {
        part: parts::Partition {
            name: "loop0".into(),
            bytes: 0,
            fs: Some("squashfs".into()),
            mounts: vec!["/snap/core".into()],
        },
        usage: Some((0, 0)),
    });
    assert_eq!((row.fill, row.share.as_str()), (None, ""));
}
