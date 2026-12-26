//! A client's side of wlr-output-management and `reprise_output_trial_v1`.

use std::sync::{Arc, Mutex};

use wayland_client::{self as wc, Connection, QueueHandle};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

use super::{ClientSide, TestClient};

client_protocol!(
    trial_client,
    "protocols/reprise-output-trial-v1.xml",
    wayland_protocols_wlr::output_management::v1::client
);

use trial_client::reprise_output_trial_manager_v1::RepriseOutputTrialManagerV1;
use trial_client::reprise_output_trial_v1::{self, RepriseOutputTrialV1};

#[derive(Default)]
pub struct Seen {
    manager: Option<ZwlrOutputManagerV1>,
    serial: u32,
    heads: Vec<SeenHead>,
    modes: Vec<(ZwlrOutputModeV1, (i32, i32))>,
}

struct SeenHead {
    head: ZwlrOutputHeadV1,
    name: String,
    modes: Vec<ZwlrOutputModeV1>,
    adaptive_sync: Option<bool>,
    serial: String,
}

impl Seen {
    fn head_mut(&mut self, head: &ZwlrOutputHeadV1) -> Option<&mut SeenHead> {
        self.heads.iter_mut().find(|h| h.head == *head)
    }
}

/// "succeeded", "failed" or "cancelled", once heard.
pub type Answer = Arc<Mutex<Option<&'static str>>>;

/// Oldest first: "started", then "kept", "reverted", "failed" or "busy".
pub type Heard = Arc<Mutex<Vec<&'static str>>>;

pub struct Trial {
    pub object: RepriseOutputTrialV1,
    pub heard: Heard,
}

impl Trial {
    pub fn heard(&self) -> Vec<&'static str> {
        self.heard.lock().unwrap().clone()
    }
}

impl TestClient {
    /// The heads it announces land in [`ClientSide::output_mgmt`].
    pub fn manage_outputs(&mut self) {
        let manager = self.bind("zwlr_output_manager_v1", 4);
        self.side.output_mgmt.manager = Some(manager);
    }

    /// The monitors of the heads it holds, by serial number.
    pub fn head_serials(&self) -> Vec<&str> {
        self.side.output_mgmt.heads.iter().map(|h| h.serial.as_str()).collect()
    }

    /// None while `name` has not said.
    pub fn adaptive_sync(&self, name: &str) -> Option<bool> {
        self.side.output_mgmt.heads.iter().find(|h| h.name == name)?.adaptive_sync
    }

    /// As `wlr-randr --output NAME --mode WxH` does, against the heads last heard.
    pub fn apply_mode(&self, name: &str, w: i32, h: i32) -> Answer {
        let (conf, answer) = self.mode_configuration(name, w, h);
        conf.apply();
        answer
    }

    /// [`TestClient::apply_mode`], covered by `trial` before its apply.
    pub fn apply_mode_covered(&self, trial: &Trial, name: &str, w: i32, h: i32) -> Answer {
        let (conf, answer) = self.mode_configuration(name, w, h);
        trial.object.cover(&conf);
        conf.apply();
        answer
    }

    /// Turn `name` off in a configuration `trial` covers, as Settings' "Show only on" does.
    pub fn apply_off_covered(&self, trial: &Trial, name: &str) -> Answer {
        let (head, conf, answer) = self.configuration(name);
        conf.disable_head(&head.head);
        trial.object.cover(&conf);
        conf.apply();
        answer
    }

    /// Head `name` with an empty configuration at the serial last heard.
    fn configuration(&self, name: &str) -> (&SeenHead, ZwlrOutputConfigurationV1, Answer) {
        let o = &self.side.output_mgmt;
        let manager = o.manager.as_ref().expect("manage_outputs first");
        let head = (o.heads.iter())
            .find(|x| x.name == name)
            .unwrap_or_else(|| panic!("{name} is announced"));
        let answer = Answer::default();
        (head, manager.create_configuration(o.serial, &self.qh(), answer.clone()), answer)
    }

    /// `name` in its `w`x`h` mode, not yet applied.
    pub fn mode_configuration(
        &self,
        name: &str,
        w: i32,
        h: i32,
    ) -> (ZwlrOutputConfigurationV1, Answer) {
        let (head, conf, answer) = self.configuration(name);
        let modes = &self.side.output_mgmt.modes;
        let mode = (head.modes.iter())
            .find(|m| modes.iter().any(|(x, size)| x == *m && *size == (w, h)))
            .unwrap_or_else(|| panic!("{name} lists {w}x{h}"));
        let ch: ZwlrOutputConfigurationHeadV1 = conf.enable_head(&head.head, &self.qh(), ());
        ch.set_mode(mode);
        (conf, answer)
    }

    /// Of `seconds`.
    pub fn begin_trial(&self, seconds: u32) -> Trial {
        let manager: RepriseOutputTrialManagerV1 = self.bind("reprise_output_trial_manager_v1", 1);
        let heard = Heard::default();
        let object = manager.begin(seconds, &self.qh(), heard.clone());
        Trial { object, heard }
    }
}

impl wc::Dispatch<ZwlrOutputManagerV1, ()> for ClientSide {
    fn event(
        st: &mut Self,
        _: &ZwlrOutputManagerV1,
        ev: zwlr_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            zwlr_output_manager_v1::Event::Head { head } => st.output_mgmt.heads.push(SeenHead {
                head,
                name: String::new(),
                modes: Vec::new(),
                adaptive_sync: None,
                serial: String::new(),
            }),
            zwlr_output_manager_v1::Event::Done { serial } => st.output_mgmt.serial = serial,
            _ => {}
        }
    }

    wc::event_created_child!(ClientSide, ZwlrOutputManagerV1, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl wc::Dispatch<ZwlrOutputHeadV1, ()> for ClientSide {
    fn event(
        st: &mut Self,
        head: &ZwlrOutputHeadV1,
        ev: zwlr_output_head_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            zwlr_output_head_v1::Event::Name { name } => {
                if let Some(h) = st.output_mgmt.head_mut(head) {
                    h.name = name;
                }
            }
            zwlr_output_head_v1::Event::Mode { mode } => {
                st.output_mgmt.modes.push((mode.clone(), (0, 0)));
                if let Some(h) = st.output_mgmt.head_mut(head) {
                    h.modes.push(mode);
                }
            }
            zwlr_output_head_v1::Event::AdaptiveSync { state } => {
                if let Some(h) = st.output_mgmt.head_mut(head) {
                    h.adaptive_sync = Some(state == wc::WEnum::Value(AdaptiveSyncState::Enabled));
                }
            }
            zwlr_output_head_v1::Event::SerialNumber { serial_number } => {
                if let Some(h) = st.output_mgmt.head_mut(head) {
                    h.serial = serial_number;
                }
            }
            zwlr_output_head_v1::Event::Finished => {
                st.output_mgmt.heads.retain(|h| h.head != *head)
            }
            _ => {}
        }
    }

    wc::event_created_child!(ClientSide, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

heard!(ClientSide, ZwlrOutputModeV1, |st, mode, ev| {
    match ev {
        zwlr_output_mode_v1::Event::Size { width, height } => {
            if let Some((_, size)) = st.output_mgmt.modes.iter_mut().find(|(m, _)| m == mode) {
                *size = (width, height);
            }
        }
        zwlr_output_mode_v1::Event::Finished => st.output_mgmt.modes.retain(|(m, _)| m != mode),
        _ => {}
    }
});

heard!(ClientSide, ZwlrOutputConfigurationV1, Answer, |_, _, ev, answer| {
    *answer.lock().unwrap() = Some(match ev {
        zwlr_output_configuration_v1::Event::Succeeded => "succeeded",
        zwlr_output_configuration_v1::Event::Failed => "failed",
        _ => "cancelled",
    });
});

wc::delegate_noop!(ClientSide: ignore ZwlrOutputConfigurationHeadV1);
wc::delegate_noop!(ClientSide: ignore RepriseOutputTrialManagerV1);

heard!(ClientSide, RepriseOutputTrialV1, Heard, |_, _, ev, heard| {
    use reprise_output_trial_v1::{Event, Reason};
    heard.lock().unwrap().push(match ev {
        Event::Started => "started",
        Event::Ended { reason } => match reason {
            wc::WEnum::Value(Reason::Kept) => "kept",
            wc::WEnum::Value(Reason::Reverted) => "reverted",
            wc::WEnum::Value(Reason::Failed) => "failed",
            wc::WEnum::Value(Reason::Busy) => "busy",
            _ => "unknown",
        },
    });
});
