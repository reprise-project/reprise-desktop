//! Messages a user session sends reprise-login over `SESSION_SOCKET`, and the ones it hears.

use serde::{Deserialize, Serialize};

use crate::Interface;
use crate::machine::ShownOutput;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionRequest {
    Hello {
        interface: Interface,
    },
    SwitchUser,
    /// The session's outputs as they run now: sent after `Hello` and on each layout change.
    Outputs {
        outputs: Vec<ShownOutput>,
    },
}

/// What reprise-login tells a session. A session skips a reply it does not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionReply {
    /// Sent before reprise-login closes a session's link because the session is not one of its own.
    Refused,
    /// The login screen's High Contrast switch, `None` while it was never switched: sent to a
    /// session reprise-login links, and again on each change.
    LoginScreen { high_contrast: Option<bool> },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::encode;

    #[test]
    fn wire_shapes_are_pinned() {
        let body = |m: &SessionRequest| encode(m).unwrap()[4..].to_vec();
        assert_eq!(
            body(&SessionRequest::Hello {
                interface: Interface::Glass
            }),
            br#"{"type":"hello","interface":"glass"}"#
        );
        assert_eq!(
            body(&SessionRequest::SwitchUser),
            br#"{"type":"switch_user"}"#
        );
        assert_eq!(
            body(&SessionRequest::Outputs {
                outputs: vec![ShownOutput {
                    name: "DP-1".into(),
                    mode: crate::machine::LoginMode {
                        width: 1920,
                        height: 1080,
                        refresh_mhz: None,
                    },
                    quarters: 4,
                    monitor: "Dell|U2720Q|".into(),
                }],
            }),
            br#"{"type":"outputs","outputs":[{"name":"DP-1","mode":{"width":1920,"height":1080,"refresh_mhz":null},"quarters":4,"monitor":"Dell|U2720Q|"}]}"#
        );
        assert_eq!(
            encode(&SessionReply::Refused).unwrap()[4..],
            *br#"{"type":"refused"}"#
        );
        assert_eq!(
            encode(&SessionReply::LoginScreen {
                high_contrast: Some(true)
            })
            .unwrap()[4..],
            *br#"{"type":"login_screen","high_contrast":true}"#
        );
        assert_eq!(
            encode(&SessionReply::LoginScreen {
                high_contrast: None
            })
            .unwrap()[4..],
            *br#"{"type":"login_screen","high_contrast":null}"#
        );
    }
}
