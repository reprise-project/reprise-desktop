//! What reprise-login hands a user's reprise-rdp over its hand-over socket: an authenticated
//! connection's socket, the RDP exchange so far and the TLS state to install in the kernel.

use std::net::SocketAddr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The user manager listens on it.
pub fn intake_path(uid: u32) -> PathBuf {
    PathBuf::from(format!("/run/user/{uid}/reprise-rdp/handover.sock"))
}

/// Replayed by the server that takes over. A `Pdu` can be the Client Info PDU, which carries the
/// password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Pdu {
        #[serde(with = "crate::frame::hex")]
        input: Zeroizing<Vec<u8>>,
        #[serde(with = "crate::frame::hex")]
        output: Zeroizing<Vec<u8>>,
    },
    SecurityUpgradeDone,
    /// CredSSP delegated `user`'s listed password. The account name alone: the client's domain
    /// is never checked, so it is not carried.
    CredsspDone {
        user: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsVersion {
    Tls12,
    Tls13,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cipher {
    Aes128Gcm,
    Aes256Gcm,
    Chacha20Poly1305,
}

/// `iv` is the full 12 bytes, `secret` the TLS 1.3 traffic secret a key update derives the next
/// keys from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectionKeys {
    pub seq: u64,
    #[serde(with = "crate::frame::hex")]
    pub key: Zeroizing<Vec<u8>>,
    #[serde(with = "crate::frame::hex")]
    pub iv: Zeroizing<Vec<u8>>,
    #[serde(with = "crate::frame::hex::option")]
    pub secret: Option<Zeroizing<Vec<u8>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsState {
    pub version: TlsVersion,
    pub cipher: Cipher,
    pub tx: DirectionKeys,
    pub rx: DirectionKeys,
    pub record_limit: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandOver {
    /// Unique while the front runs.
    pub conn: u64,
    pub user: String,
    pub peer: SocketAddr,
    /// As in the X.224 Connection Confirm.
    pub security: u32,
    pub steps: Vec<Step>,
    pub tls: TlsState,
}

/// `HandOver` always travels with exactly one fd, the client's socket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntakeMessage {
    HandOver(Box<HandOver>),
}

/// A user's reprise-rdp to reprise-login.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntakeReport {
    /// Sent on every change.
    Viewers { count: u32 },
    /// The server's accept loop took hand-over `conn`; a stopping server sends none.
    Took { conn: u64 },
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::frame::{decode, encode};

    fn body<T: Serialize>(m: &T) -> String {
        String::from_utf8(encode(m).unwrap()[4..].to_vec()).unwrap()
    }

    fn keys(byte: u8) -> DirectionKeys {
        DirectionKeys {
            seq: 3,
            key: Zeroizing::new(vec![byte; 32]),
            iv: Zeroizing::new(vec![byte; 12]),
            secret: Some(Zeroizing::new(vec![205; 48])),
        }
    }

    pub(crate) fn hand_over() -> HandOver {
        HandOver {
            conn: 9,
            user: "anna".into(),
            peer: "192.0.2.1:50000".parse().unwrap(),
            security: 2,
            steps: vec![
                Step::Pdu {
                    input: Zeroizing::new(vec![171; 4]),
                    output: Zeroizing::new(vec![205; 4]),
                },
                Step::SecurityUpgradeDone,
                Step::CredsspDone { user: "anna".into() },
            ],
            tls: TlsState {
                version: TlsVersion::Tls13,
                cipher: Cipher::Aes256Gcm,
                tx: keys(171),
                rx: keys(171),
                record_limit: 1 << 24,
            },
        }
    }

    #[test]
    fn wire_shapes_are_pinned() {
        assert_eq!(
            body(&Step::Pdu {
                input: Zeroizing::new(vec![1, 0xAB]),
                output: Zeroizing::new(vec![])
            }),
            r#"{"pdu":{"input":"01ab","output":""}}"#
        );
        assert_eq!(body(&Step::SecurityUpgradeDone), r#""security_upgrade_done""#);
        assert_eq!(body(&IntakeReport::Viewers { count: 2 }), r#"{"viewers":{"count":2}}"#);
        assert_eq!(body(&IntakeReport::Took { conn: 9 }), r#"{"took":{"conn":9}}"#);
    }

    #[test]
    fn a_hand_over_round_trips_with_its_secrets_in_hex() {
        let sent = IntakeMessage::HandOver(Box::new(hand_over()));
        let keys = format!(
            r#"{{"seq":3,"key":"{}","iv":"{}","secret":"{}"}}"#,
            "ab".repeat(32),
            "ab".repeat(12),
            "cd".repeat(48)
        );
        assert_eq!(
            body(&sent),
            format!(
                r#"{{"hand_over":{{"conn":9,"user":"anna","peer":"192.0.2.1:50000","security":2,"steps":[{{"pdu":{{"input":"abababab","output":"cdcdcdcd"}}}},"security_upgrade_done",{{"credssp_done":{{"user":"anna"}}}}],"tls":{{"version":"tls13","cipher":"aes256_gcm","tx":{keys},"rx":{keys},"record_limit":16777216}}}}}}"#
            )
        );
        assert_eq!(decode::<IntakeMessage>(body(&sent).as_bytes()).unwrap(), sent);
    }

    #[test]
    fn a_tls12_hand_over_round_trips_without_a_traffic_secret() {
        let mut handover = hand_over();
        handover.tls.version = TlsVersion::Tls12;
        handover.tls.tx.secret = None;
        handover.tls.rx.secret = None;
        let sent = IntakeMessage::HandOver(Box::new(handover));
        let json = body(&sent);
        assert!(json.contains(r#","secret":null}"#), "{json}");
        assert_eq!(decode::<IntakeMessage>(json.as_bytes()).unwrap(), sent);
    }

    #[test]
    fn debug_of_a_hand_over_never_shows_keys_or_secrets() {
        let shown = format!("{:?}", IntakeMessage::HandOver(Box::new(hand_over())));
        assert!(!shown.contains("171"), "{shown}");
        assert!(!shown.contains("205"), "{shown}");
        assert!(shown.contains(r#"user: "anna""#), "{shown}");
    }

    #[test]
    fn intake_path_is_in_the_users_runtime_dir() {
        assert_eq!(intake_path(1000), PathBuf::from("/run/user/1000/reprise-rdp/handover.sock"));
    }
}
