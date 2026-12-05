//! reprise-taskmgr-helper: the facts `/proc` keeps from users about other users' processes, for
//! Task Manager's File > Show details for all processes, and End Process on them. Task Manager
//! starts it through pkexec and talks to it over its stdin and stdout ([`proto`]); `main.rs`
//! states the trust boundary.

pub mod end;
pub mod fence;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub mod filter;
pub mod privs;
pub mod procread;
pub mod proto;
pub mod serve;

/// Where the packages install the helper; the polkit actions name this path.
pub const PATH: &str = "/usr/lib/reprise/reprise-taskmgr-helper";
