//! Whether `[display] shm_gpu_copy` can take effect on this machine: the compositor asks before
//! it opens `/dev/udmabuf`, and Settings greys its check box on the same answer.

use std::path::{Path, PathBuf};

/// The first mainline kernel with every udmabuf fix the copies rely on: pinning through
/// `memfd_pin_folios` (6.11), and the race-free seal check and the `F_SEAL_FUTURE_WRITE` check
/// (6.13).
pub const MIN_KERNEL: (u32, u32) = (6, 13);

pub const DEVICE: &str = "/dev/udmabuf";

/// Why the copies can't run here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// The GPU that draws is not an Intel integrated one.
    NotIntel,
    /// The kernel is older than [`MIN_KERNEL`].
    OldKernel,
    /// This user may not open [`DEVICE`] for reading and writing.
    NoDevice,
}

/// The answer from its facts: the drawing GPU's kernel driver and PCI slot, the kernel release
/// (`uname -r`) and whether [`DEVICE`] may be opened.
pub fn check(driver: &str, slot: &str, release: &str, device: bool) -> Result<(), Blocker> {
    if !integrated_intel(driver, slot) {
        Err(Blocker::NotIntel)
    } else if !kernel_at_least(release, MIN_KERNEL) {
        Err(Blocker::OldKernel)
    } else if !device {
        Err(Blocker::NoDevice)
    } else {
        Ok(())
    }
}

/// Whether the GPU with this kernel driver at this PCI slot is an Intel integrated one: those
/// always sit at slot 00:02.0.
pub fn integrated_intel(driver: &str, slot: &str) -> bool {
    matches!(driver, "i915" | "xe") && slot.ends_with(":00:02.0")
}

/// Whether kernel `release` (`6.13.2-arch1-1`) is `min` or later.
pub fn kernel_at_least(release: &str, min: (u32, u32)) -> bool {
    let mut parts = release
        .split(|c: char| !c.is_ascii_digit())
        .map(|p| p.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(major), Some(minor)) => (major, minor) >= min,
        _ => false,
    }
}

/// The kernel driver and PCI slot of the GPU behind DRM node `node` (a `/dev/dri` file or a link
/// to one); empty strings for what can't be read.
pub fn gpu_of(node: &Path) -> (String, String) {
    let node = std::fs::canonicalize(node).unwrap_or_else(|_| node.to_path_buf());
    let Some(name) = node.file_name() else {
        return Default::default();
    };
    let sys = Path::new("/sys/class/drm").join(name).join("device");
    let last = |p: std::io::Result<PathBuf>| {
        p.ok()
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .unwrap_or_default()
    };
    (
        last(std::fs::read_link(sys.join("driver"))),
        last(std::fs::canonicalize(&sys)),
    )
}

/// The GPU Reprise draws on: `configured` (`[display] gpu`), else the card the firmware booted
/// on, else the first card.
pub fn drawing_gpu(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(gpu) = configured {
        return Some(gpu.to_path_buf());
    }
    let mut cards: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("card") && !n.contains('-'))
        .collect();
    cards.sort();
    let booted = cards.iter().find(|c| {
        std::fs::read_to_string(format!("/sys/class/drm/{c}/device/boot_vga"))
            .is_ok_and(|v| v.trim() == "1")
    });
    let card = booted.or(cards.first())?;
    Some(Path::new("/dev/dri").join(card))
}

/// `uname -r`.
pub fn kernel_release() -> String {
    // SAFETY: an all-zero `utsname` is valid; uname fills it in.
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `uts` is a valid, writable `utsname` for the call.
    if unsafe { libc::uname(&mut uts) } != 0 {
        return String::new();
    }
    // SAFETY: uname wrote a NUL-terminated string into `release`.
    let release = unsafe { std::ffi::CStr::from_ptr(uts.release.as_ptr()) };
    release.to_string_lossy().into_owned()
}

/// Whether this user may open [`DEVICE`] for reading and writing, asked without opening it.
pub fn device_usable() -> bool {
    let path = c"/dev/udmabuf";
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    unsafe {
        libc::faccessat(
            libc::AT_FDCWD,
            path.as_ptr(),
            libc::R_OK | libc::W_OK,
            libc::AT_EACCESS,
        ) == 0
    }
}

/// The answer for this machine, drawing on `configured` (`[display] gpu`).
pub fn here(configured: Option<&Path>) -> Result<(), Blocker> {
    let (driver, slot) = drawing_gpu(configured)
        .map(|g| gpu_of(&g))
        .unwrap_or_default();
    check(&driver, &slot, &kernel_release(), device_usable())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_intel_integrated_gpus_qualify() {
        assert!(integrated_intel("i915", "0000:00:02.0"));
        assert!(integrated_intel("xe", "0000:00:02.0"));
        assert!(!integrated_intel("i915", "0000:03:00.0"), "an Arc card");
        assert!(!integrated_intel("amdgpu", "0000:00:02.0"));
        assert!(
            !integrated_intel("virtio-pci", "0000:00:02.0"),
            "a VM's GPU"
        );
        assert!(!integrated_intel("", ""));
    }

    #[test]
    fn the_kernel_must_be_6_13_or_later() {
        for new in ["6.13.0", "6.13.2-arch1-1", "6.14-rc1", "7.3.8-1-cachyos"] {
            assert!(kernel_at_least(new, MIN_KERNEL), "{new}");
        }
        for old in ["6.12.9-lts", "6.6.70", "5.19", "", "six"] {
            assert!(!kernel_at_least(old, MIN_KERNEL), "{old}");
        }
    }

    #[test]
    fn each_missing_fact_names_its_blocker() {
        let intel = ("i915", "0000:00:02.0");
        assert_eq!(check(intel.0, intel.1, "6.13.0", true), Ok(()));
        assert_eq!(
            check("amdgpu", "0000:03:00.0", "6.13.0", true),
            Err(Blocker::NotIntel)
        );
        assert_eq!(
            check(intel.0, intel.1, "6.12.9", true),
            Err(Blocker::OldKernel)
        );
        assert_eq!(
            check(intel.0, intel.1, "6.13.0", false),
            Err(Blocker::NoDevice)
        );
    }

    #[test]
    fn this_kernel_release_parses() {
        let release = kernel_release();
        assert!(
            kernel_at_least(&release, (2, 6)),
            "uname -r {release:?} reads as a version"
        );
    }
}
