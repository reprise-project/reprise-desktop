//! What the About boxes say about the machine, and account names through NSS.

use reprisebus::mutex::lock;

pub const RENDERER_ENV: &str = "REPRISE_RENDERER";
/// Unset or empty before the compositor has a GL renderer.
pub const GL_RENDERER_ENV: &str = "REPRISE_GL_RENDERER";
/// The running compositor's `--version`, without the program's name.
pub const VERSION_ENV: &str = "REPRISE_VERSION";
/// The path the session's compositor was started from.
pub const EXE_ENV: &str = "REPRISE_EXE";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub name: String,
    pub version: Option<String>,
    pub logo: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub os: OsRelease,
    pub kernel: String,
    pub arch: String,
    pub user: String,
    pub cpu: Option<String>,
    pub mhz: Option<f64>,
    pub ram: Option<u64>,
    pub hostname: String,
    pub pretty: String,
}

/// Empty without one, as os-release(5) allows.
pub fn os_release_text() -> String {
    std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default()
}

pub fn read() -> Facts {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let cpuinfo = read("/proc/cpuinfo");
    let max_khz = read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq");
    // SAFETY: getuid cannot fail and touches no memory.
    let uid = unsafe { libc::getuid() };
    let user = full_name(uid).or_else(|| std::env::var("USER").ok()).unwrap_or_default();
    Facts {
        os: os_release(&os_release_text()),
        kernel: read("/proc/sys/kernel/osrelease").trim().to_string(),
        arch: std::env::consts::ARCH.to_string(),
        user,
        cpu: cpu_model(&cpuinfo),
        mhz: cpu_mhz(&max_khz, &cpuinfo),
        ram: mem_total_kb(&read("/proc/meminfo")).map(|kb| kb * 1024),
        hostname: read("/proc/sys/kernel/hostname").trim().to_string(),
        pretty: pretty_hostname(&read("/etc/machine-info")).unwrap_or_default(),
    }
}

fn env_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| {
            let v = v.trim();
            let quoted = v.len() >= 2
                && (v.starts_with('"') && v.ends_with('"')
                    || v.starts_with('\'') && v.ends_with('\''));
            let v = if quoted { &v[1..v.len() - 1] } else { v };
            v.replace("\\\"", "\"").replace("\\\\", "\\")
        })
        .filter(|v| !v.is_empty())
}

pub fn os_release(text: &str) -> OsRelease {
    OsRelease {
        name: env_value(text, "NAME")
            .or_else(|| env_value(text, "PRETTY_NAME"))
            .unwrap_or_else(|| "Linux".into()),
        version: env_value(text, "VERSION")
            .or_else(|| env_value(text, "VERSION_ID"))
            .or_else(|| env_value(text, "BUILD_ID")),
        logo: env_value(text, "LOGO"),
    }
}

/// Whose package names to use in a hint to install a package. A system that os-release places in
/// neither family is Debian when `/etc/debian_version` exists, else Arch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Arch,
    Debian,
}

impl Family {
    pub fn pick(self, arch: &'static str, debian: &'static str) -> &'static str {
        match self {
            Family::Arch => arch,
            Family::Debian => debian,
        }
    }
}

/// Reads `ID` and `ID_LIKE`.
pub fn family_of(os_release: &str) -> Family {
    let ids = [env_value(os_release, "ID"), env_value(os_release, "ID_LIKE")];
    let debian = (ids.iter().flatten())
        .flat_map(|v| v.split_whitespace())
        .any(|id| id == "debian" || id == "ubuntu");
    if debian { Family::Debian } else { Family::Arch }
}

/// Read once.
pub fn family() -> Family {
    static FAMILY: std::sync::OnceLock<Family> = std::sync::OnceLock::new();
    *FAMILY.get_or_init(|| match family_of(&os_release_text()) {
        Family::Arch if std::path::Path::new("/etc/debian_version").exists() => Family::Debian,
        f => f,
    })
}

pub fn pretty_hostname(machine_info: &str) -> Option<String> {
    env_value(machine_info, "PRETTY_HOSTNAME")
}

fn field(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn cpu_model(cpuinfo: &str) -> Option<String> {
    field(cpuinfo, "model name")
}

/// In bytes.
pub fn mem_total() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    mem_total_kb(&meminfo).map(|kb| kb * 1024)
}

pub fn mem_total_kb(meminfo: &str) -> Option<u64> {
    field(meminfo, "MemTotal")?.split_whitespace().next()?.parse().ok()
}

/// cpufreq's `cpuinfo_max_freq`, else the first `cpu MHz` in `/proc/cpuinfo`, all a VM has.
pub fn cpu_mhz(max_freq_khz: &str, cpuinfo: &str) -> Option<f64> {
    let khz = max_freq_khz.trim().parse::<f64>().ok().map(|k| k / 1000.0);
    khz.or_else(|| field(cpuinfo, "cpu MHz")?.parse().ok()).filter(|m| *m > 0.0)
}

pub fn pretty_name(os_release: &str) -> Option<String> {
    env_value(os_release, "PRETTY_NAME")
}

/// Cores and threads. Cores are `None` where `cpuinfo` names no core ids (most ARM).
pub fn cpu_topology(cpuinfo: &str) -> (Option<usize>, usize) {
    let mut threads = 0;
    let mut cores = std::collections::BTreeSet::new();
    let mut package = String::new();
    for line in cpuinfo.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        match k.trim() {
            "processor" => threads += 1,
            "physical id" => package = v.trim().to_string(),
            "core id" => {
                cores.insert((package.clone(), v.trim().to_string()));
            }
            _ => {}
        }
    }
    ((!cores.is_empty()).then_some(cores.len()), threads)
}

pub fn mem_available_kb(meminfo: &str) -> Option<u64> {
    field(meminfo, "MemAvailable")?.split_whitespace().next()?.parse().ok()
}

/// `idle` counts the ticks spent waiting on I/O too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

pub fn parse_cpu(s: &str) -> Option<(CpuTimes, Vec<CpuTimes>)> {
    let mut all = None;
    let mut cores = Vec::new();
    for line in s.lines() {
        let mut f = line.split_whitespace();
        let Some(name) = f.next().filter(|n| n.starts_with("cpu")) else {
            continue;
        };
        // guest and guest_nice are already inside user and nice.
        let v: Vec<u64> = f.take(8).filter_map(|x| x.parse().ok()).collect();
        if v.len() < 5 {
            continue;
        }
        let t = CpuTimes { total: v.iter().sum(), idle: v[3] + v[4] };
        if name == "cpu" {
            all = Some(t);
        } else {
            cores.push(t);
        }
    }
    Some((all?, cores))
}

/// The share of the time from `prev` to `now` not spent idle, 0 to 1; None when no time passed.
pub fn busy(prev: CpuTimes, now: CpuTimes) -> Option<f64> {
    let total = now.total.checked_sub(prev.total).filter(|&t| t > 0)?;
    let idle = now.idle.saturating_sub(prev.idle).min(total);
    Some(1.0 - idle as f64 / total as f64)
}

pub fn uptime_secs(proc_uptime: &str) -> Option<u64> {
    let secs: f64 = proc_uptime.split_whitespace().next()?.parse().ok()?;
    (secs >= 0.0).then_some(secs as u64)
}

fn dmi_placeholder(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.is_empty()
        || [
            "to be filled by o.e.m.",
            "system product name",
            "system manufacturer",
            "system version",
            "default string",
            "not specified",
            "not applicable",
            "none",
            "o.e.m.",
            "oem",
            "unknown",
            "type1productconfigid",
            "0123456789",
        ]
        .contains(&l.as_str())
}

/// From DMI. Lenovo keeps a part number in `product_name` and the model in `product_version`.
/// Firmware placeholders count as unread.
pub fn hardware_model(vendor: &str, name: &str, version: &str) -> Option<String> {
    let clean = |s: &str| Some(s.trim().to_string()).filter(|s| !dmi_placeholder(s));
    let vendor = clean(vendor);
    let lenovo = vendor.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("lenovo"));
    let model = match (lenovo, clean(version)) {
        (true, Some(v)) => Some(v),
        _ => clean(name),
    };
    let vendor = vendor.map(|v| vendor_short(&v)).filter(|v| !v.is_empty());
    match (vendor, model) {
        (Some(v), Some(m)) => {
            let first = v.split_whitespace().next().unwrap_or(&v).to_lowercase();
            if m.to_lowercase().starts_with(&first) { Some(m) } else { Some(format!("{v} {m}")) }
        }
        (v, m) => v.or(m),
    }
}

pub fn pci_id(uevent: &str) -> Option<(u16, u16)> {
    let id = uevent.lines().find_map(|l| l.strip_prefix("PCI_ID="))?;
    let (v, d) = id.trim().split_once(':')?;
    Some((u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?))
}

/// From hwdata's `pci.ids`: the bracketed short name where the entry has one, after the vendor's
/// short name.
pub fn pci_name(pci_ids: &str, vendor: u16, device: u16) -> Option<String> {
    let hex = |s: &str| s.get(..4).and_then(|h| u16::from_str_radix(h, 16).ok());
    let mut vendor_name = None;
    for line in pci_ids.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(dev) = line.strip_prefix('\t') {
            if vendor_name.is_some() && !dev.starts_with('\t') && hex(dev) == Some(device) {
                let name = short_name(dev[4..].trim());
                let v = vendor_short(vendor_name.unwrap_or_default());
                return Some(if v.is_empty() || name.starts_with(&v) {
                    name
                } else {
                    format!("{v} {name}")
                });
            }
            continue;
        }
        if vendor_name.is_some() {
            return None;
        }
        if hex(line) == Some(vendor) {
            vendor_name = Some(line[4..].trim());
        }
    }
    None
}

fn short_name(name: &str) -> String {
    match (name.find('['), name.rfind(']')) {
        (Some(a), Some(b)) if a < b && !name[a + 1..b].trim().is_empty() => {
            name[a + 1..b].trim().to_string()
        }
        _ => name.to_string(),
    }
}

fn vendor_short(name: &str) -> String {
    if let (Some(a), Some(b)) = (name.find('['), name.rfind(']'))
        && a < b
    {
        return name[a + 1..b].split('/').next().unwrap_or("").trim().to_string();
    }
    let name = name.split(',').next().unwrap_or(name).trim();
    [" Corporation", " Corp.", " Inc.", " INC.", " Ltd.", " LTD."]
        .iter()
        .find_map(|s| name.strip_suffix(s))
        .unwrap_or(name)
        .trim()
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub driver: Option<String>,
    pub name: Option<String>,
}

/// `device/uevent` of each graphics card.
fn card_uevents() -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut cards: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
        })
        .collect();
    cards.sort();
    let uevent = |p: &std::path::PathBuf| std::fs::read_to_string(p.join("device/uevent")).ok();
    cards.iter().filter_map(uevent).collect()
}

/// Of the first card that has one.
pub fn video_driver() -> Option<String> {
    card_uevents().iter().find_map(|u| uevent_driver(u))
}

pub fn gpus() -> Vec<Gpu> {
    let mut pci_ids = None;
    card_uevents()
        .iter()
        .map(|u| {
            let name = pci_id(u).and_then(|(v, d)| {
                let ids = pci_ids.get_or_insert_with(|| {
                    std::fs::read_to_string("/usr/share/hwdata/pci.ids").unwrap_or_default()
                });
                pci_name(ids, v, d)
            });
            let driver = uevent_driver(u);
            Gpu { driver, name }
        })
        .filter(|g| g.driver.is_some() || g.name.is_some())
        .collect()
}

fn uevent_driver(uevent: &str) -> Option<String> {
    uevent
        .lines()
        .find_map(|l| l.strip_prefix("DRIVER="))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn read_hardware_model() -> Option<String> {
    let read =
        |f: &str| std::fs::read_to_string(format!("/sys/class/dmi/id/{f}")).unwrap_or_default();
    hardware_model(&read("sys_vendor"), &read("product_name"), &read("product_version"))
}

static OWN_NAME: std::sync::Mutex<Option<Option<String>>> = std::sync::Mutex::new(None);

/// This user's [`full_name`], else `$USER`. Cached until [`reread_own_name`].
pub fn own_name() -> Option<String> {
    let mut name = lock(&OWN_NAME);
    name.get_or_insert_with(read_own_name).clone()
}

/// True when the name changed. NSS may ask a server: call it off a loop.
pub fn reread_own_name() -> bool {
    let read = read_own_name();
    let mut name = lock(&OWN_NAME);
    let was = name.replace(read);
    was.is_some() && was != *name
}

fn read_own_name() -> Option<String> {
    if reprisekit::i18n::is_test_build() {
        return Some(TEST_OWN_NAME.to_string());
    }
    // SAFETY: getuid cannot fail and touches no memory.
    let uid = unsafe { libc::getuid() };
    full_name(uid).or_else(|| std::env::var("USER").ok().filter(|u| !u.is_empty()))
}

/// A pin that draws the name is then the same on every machine.
const TEST_OWN_NAME: &str = "builder";

/// Through NSS, so homed, sssd and LDAP users resolve too.
pub fn full_name(uid: u32) -> Option<String> {
    account(uid).map(|(_, name)| name)
}

/// The login and [`full_name`] of `uid`.
pub fn account(uid: u32) -> Option<(String, String)> {
    let entry = passwd(uid)?;
    let login = entry.name?;
    let name = display_name(&login, &entry.gecos.unwrap_or_default())?;
    Some((login, name))
}

pub fn group_name(gid: u32) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
        let mut group: libc::group = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::group = std::ptr::null_mut();
        // SAFETY: getgrgid_r writes only through the pointers, each to a live local; `buf`
        // outlives the read of `group.gr_name` below, which points into it.
        let rc = unsafe {
            libc::getgrgid_r(gid, &mut group, buf.as_mut_ptr().cast(), buf.len(), &mut result)
        };
        // A group's members fill the buffer too.
        if rc == libc::ERANGE && buf.len() < 1 << 22 {
            buf.resize(buf.len() * 4, 0);
            continue;
        }
        if rc != 0 || result.is_null() || group.gr_name.is_null() {
            return None;
        }
        // SAFETY: the call succeeded, so the name is a NUL-terminated string in `buf`.
        let name = unsafe { std::ffi::CStr::from_ptr(group.gr_name) };
        return Some(name.to_string_lossy().into_owned()).filter(|n| !n.is_empty());
    }
}

/// Whether `gid` is the group of `uid` alone: named as the user, with no other member, and nobody
/// else's login group. By `/etc/passwd` and `/etc/group`, which no server answers for; an account
/// they do not hold has none.
pub(crate) fn is_private_group(uid: u32, gid: u32) -> bool {
    let read = |file| std::fs::read(file).unwrap_or_default();
    let (passwd, group) = (read("/etc/passwd"), read("/etc/group"));
    private_group_in(
        &String::from_utf8_lossy(&passwd),
        &String::from_utf8_lossy(&group),
        (uid, gid),
    )
}

/// [`is_private_group`] by the text of the two files.
fn private_group_in(passwd: &str, group: &str, (uid, gid): (u32, u32)) -> bool {
    let of_gid = |line: &str, at: usize| {
        let fields: Vec<String> = line.split(':').map(String::from).collect();
        (fields.get(at)?.parse() == Ok(gid)).then_some(fields)
    };
    let users: Vec<_> = passwd.lines().filter_map(|l| of_gid(l, 3)).collect();
    let groups: Vec<_> = group.lines().filter_map(|l| of_gid(l, 2)).collect();
    let ([user], [group]) = (users.as_slice(), groups.as_slice()) else {
        return false;
    };
    let login = &user[0];
    let members = group.get(3).map_or("", String::as_str);
    user[2].parse() == Ok(uid)
        && group[0] == *login
        && (members.split(',')).all(|m| m.is_empty() || m == login)
}

pub fn home(uid: u32) -> Option<std::path::PathBuf> {
    passwd(uid)?.dir.map(Into::into)
}

struct Passwd {
    name: Option<String>,
    gecos: Option<String>,
    dir: Option<String>,
}

fn passwd(uid: u32) -> Option<Passwd> {
    use std::ffi::CStr;
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: `libc::passwd` is a plain C struct; all zeroes is a
        // valid value.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: getpwuid_r writes only through the three pointers, each
        // to a live local; `buf` outlives the reads of `pwd` below, whose
        // strings point into it.
        let rc = unsafe {
            libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr().cast(), buf.len(), &mut result)
        };
        if rc == libc::ERANGE && buf.len() < 64 * 1024 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() {
            return None;
        }
        let text = |p: *const libc::c_char| {
            // SAFETY: the call succeeded, so a non-null field is a
            // NUL-terminated string in `buf`, still in scope.
            (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        };
        return Some(Passwd {
            name: text(pwd.pw_name),
            gecos: text(pwd.pw_gecos),
            dir: text(pwd.pw_dir),
        });
    }
}

pub fn display_name(login: &str, gecos: &str) -> Option<String> {
    let gecos = gecos.split(',').next().unwrap_or("").trim();
    Some(if gecos.is_empty() { login } else { gecos }.to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_names_its_driver_and_a_connector_none() {
        let card = "DRIVER=amdgpu\nPCI_ID=1002:0001\nPCI_SLOT_NAME=0000:03:00.0\n";
        assert_eq!(uevent_driver(card).as_deref(), Some("amdgpu"));
        let connector = "DEVTYPE=drm_connector\n";
        assert_eq!(uevent_driver(connector), None);
    }

    #[test]
    fn a_private_group_is_named_as_its_user_and_holds_nobody_else() {
        let passwd = "root:x:0:0::/root:/bin/sh\nann:x:1000:1000:Ann,,,:/home/ann:/bin/sh\n\
                      sam:x:1001:100::/home/sam:/bin/sh\n";
        let group = "root:x:0:\nusers:x:100:\nann:x:1000:\n";
        let ann = (1000, 1000);
        assert!(private_group_in(passwd, group, ann));
        assert!(private_group_in(passwd, "ann:x:1000:ann", ann));
        for (group, why) in [
            ("ann:x:1000:sam\n", "a member"),
            ("ann:x:1000:ann,sam\n", "a member beside the user"),
            ("staff:x:1000:\n", "another name"),
            ("ann:x:1000:\nstaff:x:1000:sam\n", "a second group of the number"),
            ("ann:x:1001:\n", "not in the file"),
        ] {
            assert!(!private_group_in(passwd, group, ann), "{why}");
        }
        let shared = format!("{passwd}jan:x:1002:1000::/home/jan:/bin/sh\n");
        assert!(!private_group_in(&shared, group, ann), "jan's login group");
        assert!(!private_group_in(passwd, group, (1001, 100)), "sam's users");
        assert!(!private_group_in(passwd, group, (1001, 1000)), "ann's");
        assert!(!private_group_in("", group, ann), "an unknown account");
    }

    #[test]
    fn the_package_family_comes_from_id_and_id_like() {
        let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n";
        assert_eq!(family_of(ubuntu), Family::Debian);
        assert_eq!(family_of("ID=debian\n"), Family::Debian);
        let mint = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(family_of(mint), Family::Debian);
        assert_eq!(family_of("ID=arch\n"), Family::Arch);
        assert_eq!(family_of("ID=cachyos\nID_LIKE=arch\n"), Family::Arch);
        assert_eq!(family_of(""), Family::Arch, "no os-release");
        assert_eq!(Family::Debian.pick("geoclue", "geoclue-2.0"), "geoclue-2.0");
        assert_eq!(Family::Arch.pick("geoclue", "geoclue-2.0"), "geoclue");
    }

    #[test]
    fn reads_os_release() {
        let arch = "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n\
                    BUILD_ID=rolling\nLOGO=archlinux-logo\n";
        assert_eq!(
            os_release(arch),
            OsRelease {
                name: "Arch Linux".into(),
                version: Some("rolling".into()),
                logo: Some("archlinux-logo".into()),
            }
        );
        let debian = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\n\
                      VERSION_ID=\"12\"\nVERSION=\"12 (bookworm)\"\n";
        let d = os_release(debian);
        assert_eq!(d.name, "Debian GNU/Linux");
        assert_eq!(d.version.as_deref(), Some("12 (bookworm)"));
        assert_eq!(d.logo, None);
        assert_eq!(os_release("").name, "Linux");
    }

    #[test]
    fn reads_the_cpu_model() {
        let s = "processor\t: 0\nmodel name\t: Example CPU @ 2.00GHz\nstepping\t: 1\n";
        assert_eq!(cpu_model(s).as_deref(), Some("Example CPU @ 2.00GHz"));
        assert_eq!(cpu_model("processor\t: 0\n"), None);
    }

    #[test]
    fn reads_total_memory() {
        let s = "MemTotal:       16777216 kB\nMemFree:         1234 kB\n";
        assert_eq!(mem_total_kb(s), Some(16_777_216));
        assert_eq!(mem_total_kb("MemFree: 12 kB\n"), None);
    }

    #[test]
    fn the_top_clock_comes_from_cpufreq_then_cpuinfo() {
        let cpuinfo = "processor\t: 0\ncpu MHz\t\t: 2495.998\n";
        assert_eq!(cpu_mhz("4200000\n", cpuinfo), Some(4200.0));
        assert_eq!(cpu_mhz("", cpuinfo), Some(2495.998));
        assert_eq!(cpu_mhz("", "processor\t: 0\n"), None);
    }

    #[test]
    fn the_full_name_is_the_gecos_up_to_its_first_comma() {
        assert_eq!(display_name("jo", "Jo Doe,Room 1,,").as_deref(), Some("Jo Doe"));
        assert_eq!(display_name("sam", " ").as_deref(), Some("sam"));
        assert_eq!(display_name("", ""), None);
    }

    #[test]
    fn the_full_name_is_looked_up_through_nss() {
        // SAFETY: getuid cannot fail and touches no memory.
        let uid = unsafe { libc::getuid() };
        assert!(full_name(uid).is_some_and(|n| !n.is_empty()));
        assert!(full_name(0).is_some());
        assert_eq!(full_name(0x7fff_fff0), None);
    }

    #[test]
    fn a_test_build_names_its_user_builder_whoever_runs_it() {
        assert_eq!(own_name().as_deref(), Some("builder"));
        assert!(!reread_own_name(), "the same name");
        assert_eq!(crate::places::home_label(), "builder's Home");
    }

    #[test]
    fn the_pretty_name_is_os_releases_one_line() {
        let debian = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\n";
        assert_eq!(pretty_name(debian).as_deref(), Some("Debian GNU/Linux 12 (bookworm)"));
        assert_eq!(pretty_name("NAME=Arch\n"), None);
    }

    #[test]
    fn counts_cores_and_threads() {
        let mut s = String::new();
        for (cpu, pkg, core) in
            [(0, 0, 0), (1, 0, 1), (2, 1, 0), (3, 1, 1), (4, 0, 0), (5, 0, 1), (6, 1, 0), (7, 1, 1)]
        {
            s += &format!("processor\t: {cpu}\nphysical id\t: {pkg}\ncore id\t\t: {core}\n\n");
        }
        assert_eq!(cpu_topology(&s), (Some(4), 8));
        let arm = "processor\t: 0\nBogoMIPS\t: 48.00\n\nprocessor\t: 1\nBogoMIPS\t: 48.00\n";
        assert_eq!(cpu_topology(arm), (None, 2));
    }

    #[test]
    fn reads_available_memory_and_uptime() {
        let s = "MemTotal:       16777216 kB\nMemAvailable:    8388608 kB\n";
        assert_eq!(mem_available_kb(s), Some(8_388_608));
        assert_eq!(mem_available_kb("MemTotal: 1 kB\n"), None);
        assert_eq!(uptime_secs("11523.62 89021.10\n"), Some(11523));
        assert_eq!(uptime_secs(""), None);
    }

    #[test]
    fn the_cpu_lines_count_iowait_as_idle_and_leave_out_guest_time() {
        let text = "cpu  100 5 50 800 20 3 2 0 40 0\n\
                    cpu0 60 5 25 400 10 2 1 0 40 0\n\
                    cpu1 40 0 25 400 10 1 1 0 0 0\n\
                    intr 12345\n";
        let (all, cores) = parse_cpu(text).unwrap();
        assert_eq!(all, CpuTimes { total: 980, idle: 820 });
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].idle, 410);
        assert_eq!(parse_cpu("intr 1\n"), None);
    }

    #[test]
    fn load_is_the_share_not_spent_idle_between_two_readings() {
        let t = |total, idle| CpuTimes { total, idle };
        assert_eq!(busy(t(1000, 800), t(1400, 900)), Some(0.75));
        assert_eq!(busy(t(1000, 800), t(1000, 800)), None, "no time passed");
        assert_eq!(busy(t(1400, 900), t(1000, 800)), None, "the counters went back");
        assert_eq!(busy(t(1000, 800), t(1100, 950)), Some(0.0), "idle past total is clamped");
    }

    #[test]
    fn the_hardware_model_is_vendor_and_product() {
        assert_eq!(
            hardware_model("QEMU\n", "Standard PC (Q35 + ICH9, 2009)\n", "pc-q35-9.0\n").as_deref(),
            Some("QEMU Standard PC (Q35 + ICH9, 2009)")
        );
        assert_eq!(
            hardware_model("LENOVO\n", "21A0005EGE\n", "ThinkPad P14s Gen 2a\n").as_deref(),
            Some("LENOVO ThinkPad P14s Gen 2a")
        );
        assert_eq!(
            hardware_model("Dell Inc.", "Dell Latitude 7420", "").as_deref(),
            Some("Dell Latitude 7420")
        );
        assert_eq!(
            hardware_model("System manufacturer", "System Product Name", "System Version"),
            None
        );
        assert_eq!(hardware_model("ASUS", "To be filled by O.E.M.", "").as_deref(), Some("ASUS"));
        assert_eq!(hardware_model("", "", ""), None);
    }

    #[test]
    fn reads_the_pci_id() {
        let u = "DRIVER=amdgpu\nPCI_CLASS=30000\nPCI_ID=1002:1638\nPCI_SLOT_NAME=0000:07:00.0\n";
        assert_eq!(pci_id(u), Some((0x1002, 0x1638)));
        assert_eq!(pci_id("DRIVER=simple-framebuffer\n"), None);
    }

    #[test]
    fn names_a_pci_device_from_pci_ids() {
        let ids = "# comment\n\
                   1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
                   \t1638  Cezanne [Radeon Vega Series / Radeon Vega Mobile Series]\n\
                   \t\t17aa 509b  Radeon Vega 7\n\
                   \t744c  Navi 31 [Radeon RX 7900 XT/7900 XTX]\n\
                   10de  NVIDIA Corporation\n\
                   \t2684  AD102 [GeForce RTX 4090]\n\
                   1af4  Red Hat, Inc.\n\
                   \t1050  Virtio 1.0 GPU\n\
                   8086  Intel Corporation\n\
                   \t1050  Some Intel device\n\
                   \t46a6  Alder Lake-P GT2 [Iris Xe Graphics]\n";
        assert_eq!(
            pci_name(ids, 0x1002, 0x1638).as_deref(),
            Some("AMD Radeon Vega Series / Radeon Vega Mobile Series")
        );
        assert_eq!(pci_name(ids, 0x10de, 0x2684).as_deref(), Some("NVIDIA GeForce RTX 4090"));
        assert_eq!(pci_name(ids, 0x1af4, 0x1050).as_deref(), Some("Red Hat Virtio 1.0 GPU"));
        assert_eq!(pci_name(ids, 0x8086, 0x46a6).as_deref(), Some("Intel Iris Xe Graphics"));
        assert_eq!(pci_name(ids, 0x1002, 0x9999), None, "not under AMD");
        assert_eq!(pci_name(ids, 0x17aa, 0x509b), None, "a subsystem is no device");
        assert_eq!(pci_name("", 0x1002, 0x1638), None);
    }

    #[test]
    fn machine_info_holds_the_description() {
        let s = "PRETTY_HOSTNAME=\"Kitchen Computer\"\nICON_NAME=computer\n";
        assert_eq!(pretty_hostname(s).as_deref(), Some("Kitchen Computer"));
        assert_eq!(pretty_hostname(""), None);
    }
}
