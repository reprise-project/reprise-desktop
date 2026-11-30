//! NVIDIA GPU use through NVML, which ships with the driver as `libnvidia-ml.so.1`. The library
//! is opened at run time; without it a card shows what sysfs and fdinfo give.

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulonglong, c_void};

type Device = *mut c_void;
type Ret = c_int;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}

/// `nvmlProcessInfo_t` (`nvmlProcessInfo_v2_t`), which the `_v3` and `_v2` running-process calls
/// both fill.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessInfo {
    pid: c_uint,
    used_gpu_memory: c_ulonglong,
    gpu_instance_id: c_uint,
    compute_instance_id: c_uint,
}

/// `nvmlDeviceGet{Graphics,Compute}RunningProcesses`: the device, the array's length in and the
/// count out, the array.
type Processes = unsafe extern "C" fn(Device, *mut c_uint, *mut ProcessInfo) -> Ret;

/// `NVML_ERROR_INSUFFICIENT_SIZE`: the count out is the length needed.
const INSUFFICIENT_SIZE: Ret = 7;
/// `NVML_VALUE_NOT_AVAILABLE` as a `usedGpuMemory`.
const NOT_AVAILABLE: c_ulonglong = c_ulonglong::MAX;

struct Fns {
    by_pci: unsafe extern "C" fn(*const c_char, *mut Device) -> Ret,
    utilization: unsafe extern "C" fn(Device, *mut Utilization) -> Ret,
    memory: unsafe extern "C" fn(Device, *mut Memory) -> Ret,
    temperature: unsafe extern "C" fn(Device, c_int, *mut c_uint) -> Ret,
    fan: unsafe extern "C" fn(Device, *mut c_uint) -> Ret,
    name: unsafe extern "C" fn(Device, *mut c_char, c_uint) -> Ret,
    /// Absent from older drivers, like the three after it.
    clock: Option<unsafe extern "C" fn(Device, c_int, *mut c_uint) -> Ret>,
    power: Option<unsafe extern "C" fn(Device, *mut c_uint) -> Ret>,
    encoder: Option<unsafe extern "C" fn(Device, *mut c_uint, *mut c_uint) -> Ret>,
    decoder: Option<unsafe extern "C" fn(Device, *mut c_uint, *mut c_uint) -> Ret>,
    graphics_procs: Option<Processes>,
    compute_procs: Option<Processes>,
}

/// `nvmlClockType_t`'s graphics and memory clocks.
const CLOCK_GRAPHICS: c_int = 0;
const CLOCK_MEM: c_int = 2;

/// An initialised NVML, open until the program ends. Only the sampling thread holds it.
pub struct Nvml {
    fns: Fns,
}

// SAFETY: NVML is thread-safe, and the handle moves to the sampling thread once and stays there.
unsafe impl Send for Nvml {}

/// What NVML reports for one card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: Option<String>,
    pub busy: Option<f64>,
    pub vram: Option<(u64, u64)>,
    pub temp: Option<f64>,
    /// The fan's speed in percent of its maximum.
    pub fan: Option<u32>,
    /// Graphics and memory clocks in MHz.
    pub core_mhz: Option<u64>,
    pub mem_mhz: Option<u64>,
    pub watts: Option<f64>,
    /// The busier of the encoder and decoder, 0 to 1.
    pub video: Option<f64>,
}

/// Symbol `name` of `lib` as a function pointer of type `F`.
///
/// # Safety
/// `lib` is a live handle, and `F` is a function pointer with the symbol's true signature.
unsafe fn sym<F: Copy>(lib: *mut c_void, name: &CStr) -> Option<F> {
    // SAFETY: lib is a live handle and name a valid C string.
    let p = unsafe { libc::dlsym(lib, name.as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller names F as the symbol's type; a function pointer is pointer-sized.
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&p) })
}

impl Nvml {
    /// Opens and initialises NVML; None without the library or a driver to talk to.
    pub fn open() -> Option<Nvml> {
        let path = c"libnvidia-ml.so.1";
        // SAFETY: the path is a valid C string; dlopen returns null on failure.
        let lib = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if lib.is_null() {
            return None;
        }
        let found = (|| {
            // SAFETY: each field's type is its function's signature in nvml.h.
            let (init, fns) = unsafe {
                let init: unsafe extern "C" fn() -> Ret = sym(lib, c"nvmlInit_v2")?;
                let fns = Fns {
                    by_pci: sym(lib, c"nvmlDeviceGetHandleByPciBusId_v2")?,
                    utilization: sym(lib, c"nvmlDeviceGetUtilizationRates")?,
                    memory: sym(lib, c"nvmlDeviceGetMemoryInfo")?,
                    temperature: sym(lib, c"nvmlDeviceGetTemperature")?,
                    fan: sym(lib, c"nvmlDeviceGetFanSpeed")?,
                    name: sym(lib, c"nvmlDeviceGetName")?,
                    clock: sym(lib, c"nvmlDeviceGetClockInfo"),
                    power: sym(lib, c"nvmlDeviceGetPowerUsage"),
                    encoder: sym(lib, c"nvmlDeviceGetEncoderUtilization"),
                    decoder: sym(lib, c"nvmlDeviceGetDecoderUtilization"),
                    graphics_procs: sym(lib, c"nvmlDeviceGetGraphicsRunningProcesses_v3")
                        .or(sym(lib, c"nvmlDeviceGetGraphicsRunningProcesses_v2")),
                    compute_procs: sym(lib, c"nvmlDeviceGetComputeRunningProcesses_v3")
                        .or(sym(lib, c"nvmlDeviceGetComputeRunningProcesses_v2")),
                };
                (init, fns)
            };
            // SAFETY: nvmlInit_v2 takes nothing and returns a status.
            (unsafe { init() } == 0).then_some(fns)
        })();
        match found {
            Some(fns) => Some(Nvml { fns }),
            None => {
                // SAFETY: lib came from dlopen and nothing from it is kept.
                unsafe { libc::dlclose(lib) };
                None
            }
        }
    }

    fn device(&self, pci: &str) -> Option<Device> {
        let id = CString::new(pci).ok()?;
        let mut dev: Device = std::ptr::null_mut();
        // SAFETY: id is a valid C string and dev a valid out pointer.
        (unsafe { (self.fns.by_pci)(id.as_ptr(), &mut dev) } == 0).then_some(dev)
    }

    /// Each process's memory in bytes on the card at PCI address `pci`, every user's processes
    /// included ([`by_pid`]). None when NVML does not know the card or gives no process a value.
    pub fn process_memory(&self, pci: &str) -> Option<HashMap<i32, u64>> {
        let dev = self.device(pci)?;
        let lists: Vec<Vec<ProcessInfo>> = [self.fns.graphics_procs, self.fns.compute_procs]
            .into_iter()
            .flatten()
            .filter_map(|f| running(f, dev))
            .collect();
        by_pid(&lists)
    }

    /// The card at PCI address `pci` (`0000:01:00.0`), or None when NVML does not know it.
    pub fn card(&self, pci: &str) -> Option<Card> {
        let dev = self.device(pci)?;
        let mut util = Utilization::default();
        let mut mem = Memory::default();
        let (mut temp, mut fan) = (0, 0);
        let mut name = [0 as c_char; 96];
        // SAFETY: dev is the handle NVML gave and every out pointer is valid for its type.
        let ok = unsafe {
            [
                (self.fns.utilization)(dev, &mut util) == 0,
                (self.fns.memory)(dev, &mut mem) == 0,
                (self.fns.temperature)(dev, 0, &mut temp) == 0,
                (self.fns.fan)(dev, &mut fan) == 0,
                (self.fns.name)(dev, name.as_mut_ptr(), name.len() as c_uint) == 0,
            ]
        };
        let clock = |ty: c_int| {
            let f = self.fns.clock?;
            let mut mhz: c_uint = 0;
            // SAFETY: dev is NVML's handle and mhz a valid out pointer.
            (unsafe { f(dev, ty, &mut mhz) } == 0).then_some(u64::from(mhz))
        };
        let mut mw: c_uint = 0;
        // SAFETY: dev is NVML's handle and mw a valid out pointer.
        let watts = (self.fns.power)
            .filter(|f| unsafe { f(dev, &mut mw) } == 0)
            .map(|_| f64::from(mw) / 1000.0);
        let engine = |f: Option<unsafe extern "C" fn(Device, *mut c_uint, *mut c_uint) -> Ret>| {
            let (mut util, mut period): (c_uint, c_uint) = (0, 0);
            // SAFETY: dev is NVML's handle and both out pointers are valid.
            f.filter(|f| unsafe { f(dev, &mut util, &mut period) } == 0)
                .map(|_| f64::from(util) / 100.0)
        };
        let video = match (engine(self.fns.encoder), engine(self.fns.decoder)) {
            (Some(e), Some(d)) => Some(e.max(d)),
            (e, d) => e.or(d),
        };
        Some(Card {
            core_mhz: clock(CLOCK_GRAPHICS),
            mem_mhz: clock(CLOCK_MEM),
            watts,
            video,
            name: ok[4].then(|| {
                // SAFETY: on success NVML wrote a NUL-terminated name into the buffer.
                let n = unsafe { CStr::from_ptr(name.as_ptr()) };
                n.to_string_lossy().into_owned()
            }),
            busy: ok[0].then(|| f64::from(util.gpu) / 100.0),
            vram: ok[1].then_some((mem.used, mem.total)),
            temp: ok[2].then_some(f64::from(temp)),
            fan: ok[3].then_some(fan),
        })
    }
}

/// What running-process call `f` lists for `dev`, the array grown while NVML asks for more room
/// (a process can start between two calls).
fn running(f: Processes, dev: Device) -> Option<Vec<ProcessInfo>> {
    let mut buf = vec![ProcessInfo::default(); 64];
    for _ in 0..4 {
        let mut n = buf.len() as c_uint;
        // SAFETY: dev is NVML's handle, and n holds buf's length, which NVML fills at most.
        match unsafe { f(dev, &mut n, buf.as_mut_ptr()) } {
            0 => {
                buf.truncate(n as usize);
                return Some(buf);
            }
            INSUFFICIENT_SIZE => buf.resize(n as usize + 16, ProcessInfo::default()),
            _ => return None,
        }
    }
    None
}

/// Each process's bytes out of the graphics and compute lists: summed over its entries in one
/// list (one per MIG instance), the larger of the two lists, which each count the whole use.
/// None when no entry has a value.
fn by_pid(lists: &[Vec<ProcessInfo>]) -> Option<HashMap<i32, u64>> {
    let mut out: HashMap<i32, u64> = HashMap::new();
    for list in lists {
        let mut seen = HashSet::new();
        let mut sums: HashMap<i32, u64> = HashMap::new();
        for p in list.iter().filter(|p| p.used_gpu_memory != NOT_AVAILABLE) {
            if seen.insert((p.pid, p.gpu_instance_id, p.compute_instance_id)) {
                *sums.entry(p.pid as i32).or_insert(0) += p.used_gpu_memory;
            }
        }
        for (pid, bytes) in sums {
            let b = out.entry(pid).or_insert(0);
            *b = (*b).max(bytes);
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: c_uint, bytes: c_ulonglong, instance: c_uint) -> ProcessInfo {
        ProcessInfo {
            pid,
            used_gpu_memory: bytes,
            gpu_instance_id: instance,
            compute_instance_id: 0,
        }
    }

    #[test]
    fn a_pid_sums_over_its_instances_and_takes_the_larger_list() {
        let graphics = vec![entry(10, 100, 0), entry(10, 50, 1), entry(10, 50, 1)];
        let compute = vec![entry(10, 120, 0), entry(11, 30, 0)];
        assert_eq!(
            by_pid(&[graphics, compute]),
            Some(HashMap::from([(10, 150), (11, 30)]))
        );
    }

    #[test]
    fn lists_without_a_single_value_give_none() {
        let unknown = vec![entry(10, NOT_AVAILABLE, 0)];
        assert_eq!(by_pid(&[unknown, Vec::new()]), None);
        assert_eq!(by_pid(&[]), None);
    }
}
