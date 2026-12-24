//! The facts `/proc` keeps from users about other users' processes, and End Process on them, for
//! Task Manager. Task Manager starts the helper through pkexec and talks to it over stdin and
//! stdout ([`proto`]); `main.rs` states the trust boundary.

pub mod end;
pub mod fence;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub mod filter;
pub mod privs;
pub mod procread;
pub mod proto;
pub mod serve;

/// The polkit actions name this path.
pub const PATH: &str = "/usr/lib/reprise/reprise-taskmgr-helper";
