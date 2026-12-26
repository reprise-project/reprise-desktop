//! A client of wlr-gamma-control, as gammastep is one.

use std::io::Write;
use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};

use reprisebus::mutex::lock;
use wayland_protocols_wlr::gamma_control::v1::client::{
    zwlr_gamma_control_manager_v1::ZwlrGammaControlManagerV1,
    zwlr_gamma_control_v1::{self, ZwlrGammaControlV1},
};

use super::{ClientSide, Harness, TestClient};

/// The size of the ramp it was offered, and whether it was told `failed`.
type Heard = Arc<Mutex<(Option<u32>, bool)>>;

pub struct Gamma {
    control: ZwlrGammaControlV1,
    heard: Heard,
}

impl Gamma {
    pub fn heard(&self) -> (Option<u32>, bool) {
        *lock(&self.heard)
    }

    pub fn set(&self, ramp: &[u16]) {
        let (read, mut write) = std::io::pipe().expect("pipe");
        let bytes: Vec<u8> = ramp.iter().flat_map(|v| v.to_ne_bytes()).collect();
        write.write_all(&bytes).expect("a ramp the pipe holds");
        self.control.set_gamma(read.as_fd());
    }
}

impl Harness {
    /// `c` asks for the gamma of the output named `output`.
    pub fn take_gamma(&mut self, c: &mut TestClient, output: &str) -> Gamma {
        let manager: ZwlrGammaControlManagerV1 = c.bind("zwlr_gamma_control_manager_v1", 1);
        let heard = Heard::default();
        let output = self.bound_output(c, output);
        let control = manager.get_gamma_control(&output, &c.qh(), heard.clone());
        self.roundtrip(c);
        Gamma { control, heard }
    }
}

wayland_client::delegate_noop!(ClientSide: ZwlrGammaControlManagerV1);
heard!(ClientSide, ZwlrGammaControlV1, Heard, |_, _, ev, heard| {
    match ev {
        zwlr_gamma_control_v1::Event::GammaSize { size } => lock(heard).0 = Some(size),
        zwlr_gamma_control_v1::Event::Failed => lock(heard).1 = true,
        _ => {}
    }
});
