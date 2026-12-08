use super::*;

fn write(root: &Path, path: &str, text: &str) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn link(root: &Path, path: &str, to: &Path) {
    let p = root.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(to, p).unwrap();
}

#[test]
fn the_cpu_is_named_by_its_model() {
    let s = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 7  PRO 5850U\n";
    assert_eq!(cpu_name(s).as_deref(), Some("AMD Ryzen 7 PRO 5850U"));
    assert_eq!(cpu_name("processor\t: 0\n"), None);
}

#[test]
fn a_disk_is_active_for_the_share_of_the_time_it_had_io_in_flight() {
    let a = disk::Stat {
        read_sectors: 0,
        written_sectors: 100,
        busy_ms: 1000,
        ios: 10,
        io_ms: 40,
    };
    let b = disk::Stat {
        read_sectors: 2048,
        written_sectors: 100,
        busy_ms: 1250,
        ios: 14,
        io_ms: 50,
    };
    let r = disk_rates(a, b, 0.5);
    assert_eq!(r.active, 0.5);
    assert_eq!((r.read, r.write), (2_097_152, 0), "a MiB in half a second");
    assert_eq!(r.response_ms, Some(2.5), "10 ms over 4 requests");
    assert_eq!(
        disk_rates(b, a, 1.0).active,
        0.0,
        "a counter going back reads as idle"
    );
}

/// A machine with an NVMe disk, an Ethernet adapter, an AMD and an Intel GPU, a virtio GPU and
/// the AMD card's sensor chip.
fn machine(root: &Path) {
    write(root, "proc/cpuinfo", "model name\t: Test CPU 9000\n");
    write(root, "sys/block/nvme0n1/size", "1000\n");
    write(root, "sys/block/nvme0n1/device/model", "Disk Model\n");
    write(
        root,
        "proc/diskstats",
        " 259 0 nvme0n1 10 0 100 5 20 0 200 7 0 1000 12 0 0 0 0\n",
    );
    write(root, "sys/class/net/enp4s0/operstate", "up\n");
    write(root, "sys/class/net/enp4s0/type", "1\n");
    write(root, "sys/class/net/enp4s0/device/uevent", "");
    write(root, "sys/class/net/enp4s0/statistics/rx_bytes", "1000\n");
    write(root, "sys/class/net/enp4s0/statistics/tx_bytes", "10\n");
    let pci = root.join("sys/bus/pci");
    std::fs::create_dir_all(&pci).unwrap();
    for (n, addr, driver) in [
        (0, "0000:07:00.0", "amdgpu"),
        (1, "0000:00:02.0", "i915"),
        (2, "0000:00:01.0", "virtio_gpu"),
    ] {
        let dev = format!("sys/devices/pci0000:00/{addr}");
        write(root, &format!("{dev}/vendor"), "0x1234\n");
        write(root, &format!("{dev}/device"), "0x0001\n");
        link(root, &format!("{dev}/subsystem"), &pci);
        let drv = root.join(format!("sys/bus/pci/drivers/{driver}"));
        std::fs::create_dir_all(&drv).unwrap();
        link(root, &format!("{dev}/driver"), &drv);
        link(
            root,
            &format!("sys/class/drm/card{n}/device"),
            &root.join(&dev),
        );
    }
    let amd = "sys/devices/pci0000:00/0000:07:00.0";
    write(root, &format!("{amd}/gpu_busy_percent"), "40\n");
    write(root, &format!("{amd}/mem_info_vram_used"), "1048576\n");
    write(root, &format!("{amd}/mem_info_vram_total"), "4194304\n");
    write(root, "sys/class/hwmon/hwmon3/name", "amdgpu\n");
    write(root, "sys/class/hwmon/hwmon3/temp1_input", "52000\n");
    link(root, "sys/class/hwmon/hwmon3/device", &root.join(amd));
    write(root, "sys/class/hwmon/hwmon1/name", "k10temp\n");
    write(root, "sys/class/hwmon/hwmon1/temp1_input", "61500\n");
    link(root, "proc/40/fd/3", Path::new("/dev/dri/renderD129"));
    link(root, "proc/40/fd/4", Path::new("/home/u/notes.txt"));
}

fn fdinfo(render_ns: u64) -> String {
    format!(
        "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t9\ndrm-pdev:\t0000:00:02.0\n\
         drm-engine-render:\t{render_ns} ns\n"
    )
}

#[test]
fn every_device_is_read_and_a_gpu_without_a_counter_falls_back_to_fdinfo() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(r, "proc/40/fdinfo/3", &fdinfo(0));
    let mut s = Sampler::new(r);
    let t = Instant::now();
    let first = s.sample(t, &[(40, 7)]);
    assert_eq!(first.cpu_name, "Test CPU 9000");
    assert_eq!(first.cpu_temp, Some(61.5), "k10temp is the CPU's chip");
    assert_eq!(first.disks.len(), 1);
    assert_eq!(first.disks[0].rates, None, "nothing to measure against yet");
    assert_eq!(first.disks[0].read_total, 100 * 512);
    assert_eq!(first.nets[0].adapter.kind, net::Kind::Ethernet);
    let cards: Vec<(&str, Source)> = (first.gpus.iter())
        .map(|g| (g.card.driver.as_str(), g.source))
        .collect();
    assert_eq!(
        cards,
        [
            ("amdgpu", Source::Device),
            ("i915", Source::None),
            ("virtio_gpu", Source::None)
        ]
    );
    assert_eq!(
        first.gpus[0].temp,
        Some(52.0),
        "the chip on the card's device"
    );
    assert_eq!(first.gpus[0].vram, Some((1 << 20, 4 << 20)));

    write(
        r,
        "proc/diskstats",
        " 259 0 nvme0n1 10 0 2148 5 20 0 200 7 0 1500 12 0 0 0 0\n",
    );
    write(r, "sys/class/net/enp4s0/statistics/rx_bytes", "3000\n");
    write(r, "proc/40/fdinfo/3", &fdinfo(250_000_000));
    let next = s.sample(t + Duration::from_secs(1), &[(40, 7)]);
    let d = next.disks[0].rates.unwrap();
    assert_eq!((d.active, d.read, d.write), (0.5, 2048 * 512, 0));
    assert_eq!(next.nets[0].rate, Some(Rate { down: 2000, up: 0 }));
    assert_eq!(next.gpus[1].source, Source::OwnProcesses);
    assert_eq!(next.gpus[1].busy, Some(0.25));
    assert_eq!(next.gpus[2].busy, None, "the virtio card has no usage data");
    assert_eq!(next.proc_gpu, HashMap::from([(40, 0.25)]));
}

#[test]
fn a_sleeping_gpu_is_left_asleep() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(
        r,
        "sys/devices/pci0000:00/0000:07:00.0/power/runtime_status",
        "suspended\n",
    );
    let read = Sampler::new(r).sample(Instant::now(), &[]);
    let g = &read.gpus[0];
    assert!(g.asleep);
    assert_eq!((g.busy, g.temp), (None, None));
}

#[test]
fn nvml_lists_processes_only_on_awake_nvidia_cards_and_only_when_wanted() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(
        r,
        "sys/devices/pci0000:00/0000:07:00.0/power/runtime_status",
        "suspended\n",
    );
    let mut gpus = Sampler::new(r).sample(Instant::now(), &[]).gpus;
    for g in &mut gpus {
        g.card.driver = "nvidia".into();
    }
    assert!(gpus[0].asleep);
    assert_eq!(nvml_cards(&gpus, true), ["0000:00:02.0", "0000:00:01.0"]);
    assert!(nvml_cards(&gpus, false).is_empty());
    gpus[1].card.driver = "i915".into();
    assert_eq!(nvml_cards(&gpus, true), ["0000:00:01.0"]);
}

#[test]
fn a_pid_namespace_is_nested_when_nspid_lists_more_than_one_pid() {
    assert!(!nested_pids("Name:\tx\nNSpid:\t4242\n"));
    assert!(nested_pids("Name:\tx\nNSpid:\t4242\t17\n"));
    assert!(!nested_pids("Name:\tx\n"));
}

#[test]
fn devices_are_looked_for_again_only_after_the_rescan_interval() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    let mut s = Sampler::new(r);
    let t = Instant::now();
    s.sample(t, &[]);
    write(r, "sys/block/sda/size", "10\n");
    write(r, "sys/block/sda/device/model", "USB stick\n");
    write(
        r,
        "proc/diskstats",
        " 259 0 nvme0n1 1 0 1 1 1 0 1 1 0 1 1\n 8 0 sda 1 0 1 1 1 0 1 1 0 1 1\n",
    );
    assert_eq!(s.sample(t + Duration::from_secs(1), &[]).disks.len(), 1);
    assert_eq!(s.sample(t + RESCAN, &[]).disks.len(), 2);
}

#[test]
fn an_up_wifi_adapter_without_a_sysfs_speed_shows_its_bitrate() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    for (name, state) in [("wlan0", "up\n"), ("wlan1", "down\n")] {
        let files = [
            ("operstate", state),
            ("wireless/.keep", ""),
            ("statistics/rx_bytes", "0\n"),
            ("statistics/tx_bytes", "0\n"),
        ];
        for (file, text) in files {
            write(r, &format!("sys/class/net/{name}/{file}"), text);
        }
    }
    let mut s = Sampler::new(r);
    s.wifi = Some(wifi::Bitrates::new(|_| Some(866_700)));
    let t = Instant::now();
    s.sample(t, &[]);
    reprisebus::testbus::until("the bitrate is read", || {
        s.wifi.as_ref().unwrap().get("wlan0").is_some()
    });
    let nets = s.sample(t + Duration::from_secs(1), &[]).nets;
    let speed = |name: &str| nets.iter().find(|n| n.adapter.name == name).unwrap().speed;
    assert_eq!(speed("wlan0"), Some(866));
    assert_eq!(speed("wlan1"), None, "down");
    assert_eq!(speed("enp4s0"), None, "not Wi-Fi");
}

/// Prints what the sampler reads on this machine over a second:
/// `cargo test -p reprise-taskmgr -- --ignored --nocapture this_machine`.
#[test]
#[ignore = "prints this machine's devices, run by hand"]
fn this_machine() {
    let proc = Path::new("/proc");
    let procs = || -> Vec<(i32, u64)> {
        (crate::procfs::pids(proc).into_iter())
            .filter_map(|pid| Some((pid, crate::procfs::read_process(proc, pid)?.stat.start)))
            .collect()
    };
    let mut s = Sampler::new(Path::new("/"));
    s.proc_gpu = true;
    s.sample(Instant::now(), &procs());
    std::thread::sleep(Duration::from_secs(1));
    let mut r = s.sample(Instant::now(), &procs());
    let busiest: Vec<(i32, f64)> = {
        let mut v: Vec<(i32, f64)> = r.proc_gpu.drain().filter(|(_, u)| *u > 0.0).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    };
    println!("{r:#?}\nGPU by process: {busiest:?}");
}

#[test]
fn the_processor_is_counted_by_topology_and_its_caches_once_per_shared_set() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    for cpu in 0..4 {
        let at = format!("sys/devices/system/cpu/cpu{cpu}");
        write(r, &format!("{at}/topology/physical_package_id"), "0\n");
        write(
            r,
            &format!("{at}/topology/core_id"),
            &format!("{}\n", cpu / 2),
        );
        for (i, level, ty, size, shared) in [
            (0, 1, "Data", "32K", format!("{cpu}")),
            (1, 1, "Instruction", "32K", format!("{cpu}")),
            (
                2,
                2,
                "Unified",
                "1024K",
                format!("{}-{}", cpu / 2 * 2, cpu / 2 * 2 + 1),
            ),
            (3, 3, "Unified", "16384K", "0-3".to_string()),
        ] {
            let c = format!("{at}/cache/index{i}");
            write(r, &format!("{c}/level"), &format!("{level}\n"));
            write(r, &format!("{c}/type"), &format!("{ty}\n"));
            write(r, &format!("{c}/size"), &format!("{size}\n"));
            write(r, &format!("{c}/shared_cpu_list"), &format!("{shared}\n"));
        }
        write(
            r,
            &format!("{at}/cpufreq/scaling_cur_freq"),
            &format!("{}\n", 1_000_000 * (cpu + 1)),
        );
    }
    let freq = "sys/devices/system/cpu/cpu0/cpufreq";
    write(r, &format!("{freq}/amd_pstate_nominal_freq"), "3800000\n");
    write(r, &format!("{freq}/scaling_driver"), "amd-pstate-epp\n");
    write(r, &format!("{freq}/scaling_governor"), "powersave\n");
    write(r, "proc/uptime", "3974.52 12000.00\n");
    write(r, "sys/class/powercap/intel-rapl:0/name", "package-0\n");
    write(r, "sys/class/powercap/intel-rapl:0/energy_uj", "1000000\n");
    write(r, "sys/class/powercap/intel-rapl:0:0/name", "core\n");
    write(r, "sys/class/powercap/intel-rapl:0:0/energy_uj", "900000\n");
    write(
        r,
        "sys/class/powercap/intel-rapl-mmio:0/name",
        "package-0\n",
    );
    write(
        r,
        "sys/class/powercap/intel-rapl-mmio:0/energy_uj",
        "1000000\n",
    );
    let cpus = cpu::cpus(r);
    let l = cpu::layout(r, &cpus, "flags\t\t: fpu svm hypervisor\n");
    assert_eq!((l.sockets, l.cores, l.logical), (1, 2, 4));
    assert_eq!(
        l.caches,
        [Some(256 << 10), Some(2 << 20), Some(16 << 20)],
        "L1 per thread, L2 per core, one L3"
    );
    assert_eq!((l.virtualization, l.guest), (Some("AMD-V"), true));
    assert_eq!(l.base_khz, Some(3_800_000));
    assert_eq!(l.driver.as_deref(), Some("amd-pstate-epp"));
    let mut m = cpu::Meter::default();
    let t = Instant::now();
    let first = m.sample(r, &cpus, t);
    assert_eq!(first.khz, Some(2_500_000), "the mean of the four");
    assert_eq!(first.uptime_secs, Some(3974));
    assert_eq!(first.watts, None, "nothing to measure against yet");
    write(r, "sys/class/powercap/intel-rapl:0/energy_uj", "7000000\n");
    write(
        r,
        "sys/class/powercap/intel-rapl-mmio:0/energy_uj",
        "7000000\n",
    );
    let next = m.sample(r, &cpus, t + Duration::from_secs(1));
    assert_eq!(
        next.watts,
        Some(6.0),
        "the package zone once, not its core subzone or its MMIO twin"
    );
    assert_eq!(next.governor.as_deref(), Some("powersave"));
    assert_eq!(next.energy_preference, None);
    let bare = tempfile::tempdir().unwrap();
    write(
        bare.path(),
        "proc/cpuinfo",
        "cpu MHz\t\t: 2400.000\ncpu MHz\t\t: 2600.500\n",
    );
    assert_eq!(
        cpu::Meter::default().sample(bare.path(), &[], t).khz,
        Some(2_500_250),
        "cpuinfo's speeds without cpufreq"
    );
}

#[test]
fn memory_modules_come_from_udevs_dmi_record() {
    let db = "E:MEMORY_ARRAY_NUM_DEVICES=4\nE:MEMORY_DEVICE_0_SIZE=17179869184\n\
              E:MEMORY_DEVICE_0_FORM_FACTOR=SODIMM\nE:MEMORY_DEVICE_0_TYPE=DDR5\n\
              E:MEMORY_DEVICE_0_SPEED_MTS=5600\nE:MEMORY_DEVICE_0_CONFIGURED_SPEED_MTS=5200\n\
              E:MEMORY_DEVICE_1_PRESENT=0\nE:MEMORY_DEVICE_2_SIZE=17179869184\n";
    let m = mem::parse(db);
    assert_eq!(
        m.speed,
        Some(5200),
        "the configured speed before the rated one"
    );
    assert_eq!(
        m.slots,
        Some((2, 4)),
        "an empty slot and one with no size are not used"
    );
    assert_eq!(m.form_factor.as_deref(), Some("SODIMM"));
    assert_eq!(m.kind.as_deref(), Some("DDR5"));
    let vm = mem::parse(
        "E:MEMORY_ARRAY_NUM_DEVICES=1\nE:MEMORY_DEVICE_0_SIZE=1024\nE:MEMORY_DEVICE_0_TYPE=RAM\nE:MEMORY_DEVICE_0_FORM_FACTOR=Other\n",
    );
    assert_eq!((vm.kind.as_deref(), vm.form_factor), (Some("RAM"), None));
    assert_eq!(mem::parse(""), mem::Modules::default());
}

#[test]
fn partitions_gather_their_mounts_through_stacked_devices_and_udevs_file_system() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    let disk = "sys/block/nvme0n1";
    write(r, &format!("{disk}/size"), "4000\n");
    write(r, &format!("{disk}/device/serial"), "  SN0001  \n");
    write(r, &format!("{disk}/wwid"), "eui.ace42e0001\n");
    for (p, size, dev) in [
        ("nvme0n1p1", "1000", "259:1"),
        ("nvme0n1p2", "2000", "259:2"),
        ("nvme0n1p3", "500", "259:3"),
        ("nvme0n1p4", "3000", "259:4"),
    ] {
        write(r, &format!("{disk}/{p}/partition"), "1\n");
        write(r, &format!("{disk}/{p}/size"), &format!("{size}\n"));
        write(r, &format!("{disk}/{p}/dev"), &format!("{dev}\n"));
    }
    write(r, &format!("{disk}/nvme0n1p2/holders/dm-0"), "");
    write(r, "sys/block/dm-0/holders/.keep", "");
    write(r, "run/udev/data/b259:2", "E:ID_FS_TYPE=crypto_LUKS\n");
    write(r, "run/udev/data/b259:3", "E:ID_FS_TYPE=swap\n");
    write(r, &format!("{disk}/nvme0n1p4/holders/dm-1"), "");
    write(r, &format!("{disk}/nvme0n1p4/holders/dm-2"), "");
    link(r, "dev/mapper/root", Path::new("../dm-0"));
    link(r, "dev/mapper/vg-var", Path::new("../dm-1"));
    link(r, "dev/mapper/vg-home", Path::new("../dm-2"));
    let mounts = parts::parse_mounts(
        r,
        "/dev/nvme0n1p1 /boot vfat rw 0 0\n/dev/mapper/root / btrfs rw,subvol=/@ 0 0\n\
         /dev/mapper/root /srv\\040data btrfs rw,subvol=/@srv 0 0\nproc /proc proc rw 0 0\n\
         /dev/mapper/vg-var /var ext4 rw 0 0\n/dev/mapper/vg-home /home xfs rw 0 0\n",
    );
    let got = parts::scan(r, "nvme0n1", &mounts);
    let summary: Vec<(&str, Option<&str>, Vec<&str>, u64)> = (got.iter())
        .map(|(p, _)| {
            let m = p.mounts.iter().map(String::as_str).collect();
            (p.name.as_str(), p.fs.as_deref(), m, p.bytes)
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("nvme0n1p1", Some("vfat"), vec!["/boot"], 1000 * 512),
            (
                "nvme0n1p2",
                Some("btrfs"),
                vec!["/", "/srv data"],
                2000 * 512
            ),
            ("nvme0n1p3", Some("swap"), vec![], 500 * 512),
            ("nvme0n1p4", Some("ext4"), vec!["/var", "/home"], 3000 * 512),
        ],
        "the LUKS partition holds the btrfs file system and its subvolumes, the LVM one two volumes"
    );
    let size = |m: &parts::Mount| match m.target.as_str() {
        "/" => Some((10, 100)),
        "/var" => Some((5, 20)),
        "/home" => Some((7, 30)),
        t => panic!("{t} is a second mount of a file system already counted"),
    };
    assert_eq!(parts::usage_of(&got[1].1, size), Some((10, 100)));
    assert_eq!(
        parts::usage_of(&got[3].1, size),
        Some((12, 50)),
        "both volumes on the physical volume"
    );
    assert_eq!(parts::usage_of(&got[2].1, size), None, "not mounted");
    std::fs::create_dir_all(r.join("boot")).unwrap();
    assert!(parts::usage(r, &got[0].1[0]).is_some_and(|(u, t)| u <= t && t > 0));
    let disks = disk::scan(r, false);
    assert_eq!(disks[0].kind, disk::Kind::Nvme);
    assert_eq!(disks[0].serial.as_deref(), Some("SN0001"));
    assert_eq!(disks[0].wwn.as_deref(), Some("eui.ace42e0001"));
}

/// Logical processor `cpu`'s topology under `root`: its package, `core_id` and the threads of
/// its core.
fn topology(root: &Path, cpu: usize, package: usize, core_id: usize, threads: &str) {
    let at = format!("sys/devices/system/cpu/cpu{cpu}/topology");
    write(
        root,
        &format!("{at}/physical_package_id"),
        &format!("{package}\n"),
    );
    write(root, &format!("{at}/core_id"), &format!("{core_id}\n"));
    write(
        root,
        &format!("{at}/core_cpus_list"),
        &format!("{threads}\n"),
    );
    write(
        root,
        &format!("{at}/thread_siblings_list"),
        &format!("{threads}\n"),
    );
}

#[test]
fn cores_are_counted_by_their_threads_where_core_id_repeats_across_clusters_and_dies() {
    let arm = tempfile::tempdir().unwrap();
    for (cpu, id) in [0, 1, 2, 3, 0, 1, 0, 1].into_iter().enumerate() {
        topology(arm.path(), cpu, 0, id, &cpu.to_string());
    }
    let l = cpu::layout(arm.path(), &cpu::cpus(arm.path()), "");
    assert_eq!((l.sockets, l.cores, l.logical), (1, 8, 8));

    let amd = tempfile::tempdir().unwrap();
    for cpu in 0..16 {
        let core = cpu % 8;
        topology(
            amd.path(),
            cpu,
            0,
            core % 4,
            &format!("{core},{}", core + 8),
        );
    }
    let l = cpu::layout(amd.path(), &cpu::cpus(amd.path()), "");
    assert_eq!((l.sockets, l.cores, l.logical), (1, 8, 16));
}

#[test]
fn memory_slots_span_every_array() {
    let mut db = String::from("E:MEMORY_ARRAY_NUM_DEVICES=4\nE:MEMORY_ARRAY_NUM_DEVICES=4\n");
    for i in 0..8 {
        let size = if i % 2 == 0 { "17179869184" } else { "0" };
        db += &format!("E:MEMORY_DEVICE_{i}_SIZE={size}\n");
    }
    db += "E:MEMORY_DEVICE_7_TYPE=DDR4\n";
    let m = mem::parse(&db);
    assert_eq!(m.slots, Some((4, 8)));
    assert_eq!(m.kind, None, "the module in slot 7 has no size");
}

#[test]
fn usage_skips_fuse_and_a_mount_point_that_reports_another_device() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    std::fs::create_dir_all(r.join("mnt")).unwrap();
    let here = std::os::unix::fs::MetadataExt::dev(&std::fs::metadata(r).unwrap());
    let (major, minor) = (libc::major(here), libc::minor(here));
    write(r, "sys/class/block/sdb1/dev", &format!("{major}:{minor}\n"));
    write(
        r,
        "sys/class/block/sdc1/dev",
        &format!("{major}:{}\n", minor + 1),
    );
    let mounts = parts::parse_mounts(
        r,
        "/dev/sdb1 /mnt ext4 rw 0 0\n/dev/sdc1 /mnt vfat rw 0 0\n/dev/sdd1 /mnt fuseblk rw 0 0\n\
         /dev/sde1 /mnt btrfs rw 0 0\n",
    );
    assert!(parts::usage(r, &mounts[0]).is_some());
    assert_eq!(
        parts::usage(r, &mounts[1]),
        None,
        "unmounted since: the mount point is the parent file system's"
    );
    assert_eq!(
        parts::usage(r, &mounts[3]),
        None,
        "an unmounted btrfs's mount point is on the directory it is in"
    );
    let stat = |m: &parts::Mount| -> Option<(u64, u64)> {
        assert_ne!(m.fs, "fuseblk", "statvfs on FUSE waits on its daemon");
        Some((1, 2))
    };
    assert_eq!(parts::usage_of(&mounts[2..3], stat), None);
}

#[test]
fn a_block_whose_first_mount_does_not_answer_is_read_at_the_next() {
    let m = |target: &str| parts::Mount {
        block: "sda2".into(),
        target: target.into(),
        fs: "btrfs".into(),
        dev: None,
        automount: false,
    };
    let on = [m("/a"), m("/b"), m("/c")];
    let stat = |m: &parts::Mount| (m.target != "/a").then_some((10, 100));
    assert_eq!(parts::usage_of(&on, stat), Some((10, 100)));
}

#[test]
fn a_mount_under_an_autofs_directory_is_an_automount() {
    let root = tempfile::tempdir().unwrap();
    let mounts = parts::parse_mounts(
        root.path(),
        "auto /media/auto autofs rw 0 0\n/dev/sdb1 /media/auto/usb vfat rw 0 0\n\
         /dev/sdc1 /media/autox ext4 rw 0 0\n",
    );
    assert_eq!(
        mounts.iter().map(|m| m.automount).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn an_automounted_file_system_is_statted_once_and_not_on_every_sample() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(r, "sys/block/nvme0n1/nvme0n1p1/partition", "1\n");
    write(r, "sys/block/nvme0n1/nvme0n1p1/size", "100\n");
    write(r, "sys/block/nvme0n1/nvme0n1p2/partition", "1\n");
    write(r, "sys/block/nvme0n1/nvme0n1p2/size", "100\n");
    std::fs::create_dir_all(r.join("efi")).unwrap();
    std::fs::create_dir_all(r.join("data")).unwrap();
    write(
        r,
        "proc/self/mounts",
        "systemd-1 /efi autofs rw 0 0\n/dev/nvme0n1p1 /efi vfat rw 0 0\n\
         /dev/nvme0n1p2 /data ext4 rw 0 0\n",
    );
    let mounts = parts::read_mounts(r);
    assert_eq!(
        mounts.iter().map(|m| m.automount).collect::<Vec<_>>(),
        [true, false],
        "the vfat mount stands under an autofs one; autofs itself is no block device"
    );
    let mut s = Sampler::new(r);
    let t = Instant::now();
    let usage = |read: Readings| -> Vec<bool> {
        read.disks[0]
            .parts
            .iter()
            .map(|p| p.usage.is_some())
            .collect()
    };
    assert_eq!(usage(s.sample(t, &[])), [true, true]);
    std::fs::remove_dir(r.join("efi")).unwrap();
    std::fs::remove_dir(r.join("data")).unwrap();
    assert_eq!(
        usage(s.sample(t + Duration::from_secs(1), &[])),
        [true, false],
        "the automount keeps its first reading; the other is statted again"
    );
}

#[test]
fn an_automount_whose_read_fails_is_read_again_at_widening_gaps() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(r, "sys/block/nvme0n1/nvme0n1p1/partition", "1\n");
    write(r, "sys/block/nvme0n1/nvme0n1p1/size", "100\n");
    write(
        r,
        "proc/self/mounts",
        "systemd-1 /efi autofs rw 0 0\n/dev/nvme0n1p1 /efi vfat rw 0 0\n",
    );
    let mut s = Sampler::new(r);
    let t = Instant::now();
    let at = |s: &mut Sampler, secs| {
        let read = s.sample(t + Duration::from_secs(secs), &[]);
        read.disks[0].parts[0].usage.is_some()
    };
    assert!(!at(&mut s, 0), "no folder to read yet");
    assert!(!at(&mut s, 10), "read again at the next rescan, and failed");
    std::fs::create_dir_all(r.join("efi")).unwrap();
    assert!(!at(&mut s, 20), "the next read waits twice as long");
    assert!(at(&mut s, 30));
}

#[test]
fn a_failing_automount_is_read_again_at_most_ten_minutes_apart_and_afresh_once_remounted() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(r, "sys/block/nvme0n1/nvme0n1p1/partition", "1\n");
    write(r, "sys/block/nvme0n1/nvme0n1p1/size", "100\n");
    let mounted = "systemd-1 /efi autofs rw 0 0\n/dev/nvme0n1p1 /efi vfat rw 0 0\n";
    write(r, "proc/self/mounts", mounted);
    let mut s = Sampler::new(r);
    let t = Instant::now();
    let at = |s: &mut Sampler, secs| {
        let read = s.sample(t + Duration::from_secs(secs), &[]);
        read.disks[0].parts[0].usage.is_some()
    };
    // Waits of 10, 20, 40 ... 320 s, then 600 s where doubling would give 640.
    for secs in [0, 10, 30, 70, 150, 310, 630] {
        assert!(!at(&mut s, secs), "read at {secs} s, and failed");
    }
    std::fs::create_dir_all(r.join("efi")).unwrap();
    assert!(!at(&mut s, 1220));
    assert!(at(&mut s, 1230), "read again 600 s after the last try");

    write(r, "proc/self/mounts", "");
    at(&mut s, 1240);
    std::fs::remove_dir(r.join("efi")).unwrap();
    write(r, "proc/self/mounts", mounted);
    assert!(!at(&mut s, 1250), "mounted again: read at once, and failed");
    std::fs::create_dir_all(r.join("efi")).unwrap();
    assert!(at(&mut s, 1260), "the waits start over at 10 s");
}

#[test]
fn a_root_mounted_without_an_initramfs_is_found_by_its_device_number() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    let here = std::os::unix::fs::MetadataExt::dev(&std::fs::metadata(r).unwrap());
    let dev = format!("{}:{}", libc::major(here), libc::minor(here));
    let part = r.join("sys/devices/platform/mmc/block/mmcblk0/mmcblk0p2");
    std::fs::create_dir_all(&part).unwrap();
    link(r, &format!("sys/dev/block/{dev}"), &part);
    write(r, "sys/class/block/mmcblk0p2/dev", &format!("{dev}\n"));
    let m = parts::parse_mounts(r, "/dev/root / ext4 rw 0 0\n/dev/root / btrfs rw 0 0\n");
    assert_eq!(m[0].block, "mmcblk0p2");
    assert_eq!(m[0].dev.as_deref(), Some(dev.as_str()));
    assert_eq!(
        (m[1].block.as_str(), m[1].dev.as_deref()),
        ("root", None),
        "btrfs reports an anonymous device"
    );
}

#[test]
fn a_disk_in_a_partitioned_md_array_lists_the_arrays_mounts() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    for d in ["sda", "sdb"] {
        write(r, &format!("sys/block/{d}/size"), "1000\n");
        write(r, &format!("sys/block/{d}/holders/md0"), "");
    }
    write(r, "sys/block/md0/md0p1/partition", "1\n");
    let mounts = parts::parse_mounts(r, "/dev/md0p1 /data ext4 rw 0 0\n");
    let got = parts::scan(r, "sda", &mounts);
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].0.name.as_str(), got[0].0.mounts.as_slice()),
        ("sda", &["/data".to_string()][..])
    );
}

#[test]
fn the_cpu_draw_comes_from_its_sensor_chip_where_rapl_is_unreadable() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    write(r, "sys/class/hwmon/hwmon2/name", "zenpower\n");
    write(r, "sys/class/hwmon/hwmon2/power1_input", "35500000\n");
    let read = Sampler::new(r).sample(Instant::now(), &[]);
    assert_eq!(read.cpu_live.watts, Some(35.5));
    assert_eq!(
        read.cpu_temp,
        Some(61.5),
        "k10temp still gives the temperature"
    );
}

#[test]
fn static_figures_are_read_again_only_at_the_rescan() {
    let root = tempfile::tempdir().unwrap();
    let r = root.path();
    machine(r);
    topology(r, 0, 0, 0, "0");
    write(
        r,
        "sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
        "1000000\n",
    );
    write(r, "sys/class/net/enp4s0/address", "84:47:09:80:49:1e\n");
    let mut s = Sampler::new(r);
    let t = Instant::now();
    s.sample(t, &[]);
    topology(r, 1, 0, 1, "1");
    write(
        r,
        "sys/devices/system/cpu/cpu1/cpufreq/scaling_cur_freq",
        "3000000\n",
    );
    write(r, "sys/class/net/enp4s0/address", "84:47:09:80:49:1f\n");
    let next = s.sample(t + Duration::from_secs(1), &[]);
    assert_eq!(next.cpu_live.khz, Some(1_000_000));
    assert_eq!(
        next.nets[0].hw_address.as_deref(),
        Some("84:47:09:80:49:1E")
    );
    let later = s.sample(t + RESCAN, &[]);
    assert_eq!(
        (later.cpu.logical, later.cpu_live.khz),
        (2, Some(2_000_000))
    );
    assert_eq!(
        later.nets[0].hw_address.as_deref(),
        Some("84:47:09:80:49:1F")
    );
}
