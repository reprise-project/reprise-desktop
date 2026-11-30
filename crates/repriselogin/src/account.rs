//! A user's requests about their own Remote Desktop password over `ACCOUNT_SOCKET`.

use std::fmt;
use std::hint::black_box;

use md4::{Digest, Md4};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const ACCOUNT_SOCKET: &str = "/run/reprise-login/account.sock";
/// Characters a Remote Desktop password has at least.
pub const MIN_REMOTE_PASSWORD: usize = 12;

/// The 300 most common passwords of 12 or more characters, lowercased, from the
/// xato-net-10-million-passwords-1000000 list in SecLists (github.com/danielmiessler/SecLists),
/// crude words left out. Copyright (c) 2018 Daniel Miessler, MIT licence; its text is in
/// packaging/third-party-notices.
const COMMON: &str = include_str!("common-passwords.txt");

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountRequest {
    Status,
    SetRemotePassword {
        #[serde(with = "crate::frame::hex::text")]
        login_password: Zeroizing<String>,
        #[serde(with = "crate::frame::hex::text")]
        remote_password: Zeroizing<String>,
    },
    ClearRemotePassword {
        #[serde(with = "crate::frame::hex::text")]
        login_password: Zeroizing<String>,
    },
}

impl fmt::Debug for AccountRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = format_args!("<redacted>");
        match self {
            AccountRequest::Status => f.write_str("Status"),
            AccountRequest::SetRemotePassword { .. } => f
                .debug_struct("SetRemotePassword")
                .field("login_password", &redacted)
                .field("remote_password", &redacted)
                .finish(),
            AccountRequest::ClearRemotePassword { .. } => f
                .debug_struct("ClearRemotePassword")
                .field("login_password", &redacted)
                .finish(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountReply {
    Status {
        remote_password: RemotePassword,
        access: RemoteAccess,
    },
    Done,
    Refused {
        reason: AccountRefusal,
    },
}

/// Whether the caller may set a Remote Desktop password, as the login manager decides it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAccess {
    Allowed,
    /// Remote logins are off on this computer.
    Off,
    /// The caller is not in `group`, whose members may log on remotely.
    NotInGroup {
        group: String,
    },
    /// root never logs on remotely.
    Root,
}

/// Whether the caller has a Remote Desktop password.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePassword {
    Unset,
    Set,
    /// Set under a lower minimum than [`MIN_REMOTE_PASSWORD`], so it may be shorter.
    TooShort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountRefusal {
    WrongPassword,
    TooShort,
    SameAsLogin,
    TooCommon,
    NotRemoteUser,
    Busy,
    Failed,
}

/// Why `remote` can't be the Remote Desktop password of an account whose login password is
/// `login`, if it can't.
pub fn refusal(login: &str, remote: &str) -> Option<AccountRefusal> {
    if remote.chars().count() < MIN_REMOTE_PASSWORD {
        return Some(AccountRefusal::TooShort);
    }
    if same_hash(&nt_hash(login), &nt_hash(remote)) {
        return Some(AccountRefusal::SameAsLogin);
    }
    let mut chars = remote.chars();
    let first = chars.next();
    let repeated = chars.all(|c| Some(c) == first);
    // The list is ASCII, so an ASCII fold matches every entry without copying the password.
    let common = COMMON.lines().any(|c| c.eq_ignore_ascii_case(remote));
    (repeated || common).then_some(AccountRefusal::TooCommon)
}

/// The NT hash NTLM checks against: MD4 of the UTF-16LE password, in uppercase hex.
pub fn nt_hash(password: &str) -> Zeroizing<String> {
    let mut utf16 = Zeroizing::new(Vec::with_capacity(password.len() * 2));
    for unit in password.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let digest = Zeroizing::new(<[u8; 16]>::from(Md4::digest(&*utf16)));
    let mut hex = Zeroizing::new(String::with_capacity(32));
    for b in digest.iter() {
        for nibble in [b >> 4, b & 15] {
            hex.push(char::from(b"0123456789ABCDEF"[usize::from(nibble)]));
        }
    }
    hex
}

/// Compares two NT hashes in a time that depends on their length only.
pub fn same_hash(a: &str, b: &str) -> bool {
    let (a, b) = (black_box(a.as_bytes()), black_box(b.as_bytes()));
    a.len() == b.len() && black_box(a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y))) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{decode, encode};

    #[test]
    fn nt_hash_of_password_is_the_known_value() {
        assert_eq!(*nt_hash("password"), "8846F7EAEE8FB117AD06BDD830B7586C");
        assert_eq!(*nt_hash(""), "31D6CFE0D16AE931B73C59D7E0C089C0");
    }

    #[test]
    fn same_hash_is_true_for_equal_hashes_only() {
        let hash = nt_hash("password");
        assert!(same_hash(&hash, "8846F7EAEE8FB117AD06BDD830B7586C"));
        assert!(!same_hash(&hash, "8846F7EAEE8FB117AD06BDD830B7586D"));
        assert!(!same_hash(&hash, "8846F7EAEE8FB117AD06BDD830B7586"));
        assert!(!same_hash(&hash, ""));
    }

    #[test]
    fn nt_hash_encodes_past_the_basic_plane() {
        assert_eq!(nt_hash("é𝄞").len(), 32);
        assert_ne!(nt_hash("é𝄞"), nt_hash("e"));
    }

    #[test]
    fn a_remote_password_is_refused_below_twelve_characters() {
        assert_eq!(
            refusal("login", "tr0ub4dor&3"),
            Some(AccountRefusal::TooShort)
        );
        assert_eq!(refusal("login", "tr0ub4dor&3x"), None);
        assert_eq!(
            refusal("login", "ééééééééééé"),
            Some(AccountRefusal::TooShort),
            "11 characters in 22 bytes"
        );
    }

    #[test]
    fn a_remote_password_equal_to_the_login_password_is_refused() {
        assert_eq!(
            refusal("correct horse", "correct horse"),
            Some(AccountRefusal::SameAsLogin)
        );
    }

    #[test]
    fn a_common_remote_password_is_refused_in_any_case() {
        for common in [
            "password1234",
            "Password1234",
            "1QAZ2WSX3EDC",
            "qwertyuiop123",
        ] {
            assert_eq!(
                refusal("login", common),
                Some(AccountRefusal::TooCommon),
                "{common}"
            );
        }
        assert_eq!(refusal("login", "password1234!"), None);
    }

    #[test]
    fn a_remote_password_of_one_character_repeated_is_refused_as_common() {
        for repeated in ["zzzzzzzzzzzz", "éééééééééééé", "            "] {
            assert_eq!(
                refusal("login", repeated),
                Some(AccountRefusal::TooCommon),
                "{repeated:?}"
            );
        }
        assert_eq!(refusal("login", "zzzzzzzzzzzy"), None);
    }

    #[test]
    fn the_common_list_holds_only_lowercase_passwords_long_enough_to_pass_the_length_check() {
        let all: Vec<_> = COMMON.lines().collect();
        assert_eq!(all.len(), 300);
        for p in all {
            assert!(p.chars().count() >= MIN_REMOTE_PASSWORD, "{p}");
            assert_eq!(p, p.to_lowercase(), "{p}");
        }
    }

    fn body<T: serde::Serialize>(m: &T) -> String {
        String::from_utf8(encode(m).unwrap()[4..].to_vec()).unwrap()
    }

    #[test]
    fn wire_shapes_are_pinned() {
        assert_eq!(
            body(&AccountReply::Refused {
                reason: AccountRefusal::SameAsLogin
            }),
            r#"{"refused":{"reason":"same_as_login"}}"#
        );
        assert_eq!(body(&AccountRequest::Status), r#""status""#);
        assert_eq!(
            body(&AccountReply::Status {
                remote_password: RemotePassword::TooShort,
                access: RemoteAccess::NotInGroup {
                    group: "rdp users".into()
                },
            }),
            r#"{"status":{"remote_password":"too_short","access":{"not_in_group":{"group":"rdp users"}}}}"#
        );
    }

    #[test]
    fn a_set_remote_password_round_trips_with_both_passwords_in_hex() {
        let sent = AccountRequest::SetRemotePassword {
            login_password: Zeroizing::new("hunter2".into()),
            remote_password: Zeroizing::new("sw\"ordfish".into()),
        };
        let json = body(&sent);
        assert_eq!(
            json,
            r#"{"set_remote_password":{"login_password":"68756e74657232","remote_password":"7377226f726466697368"}}"#
        );
        assert_eq!(decode::<AccountRequest>(json.as_bytes()).unwrap(), sent);
    }

    #[test]
    fn a_clear_remote_password_round_trips_with_its_password_in_hex() {
        let sent = AccountRequest::ClearRemotePassword {
            login_password: Zeroizing::new("é𝄞".into()),
        };
        let json = body(&sent);
        assert_eq!(
            json,
            r#"{"clear_remote_password":{"login_password":"c3a9f09d849e"}}"#
        );
        assert_eq!(decode::<AccountRequest>(json.as_bytes()).unwrap(), sent);
    }

    #[test]
    fn debug_of_an_account_request_never_shows_either_password() {
        let set = AccountRequest::SetRemotePassword {
            login_password: Zeroizing::new("hunter2".into()),
            remote_password: Zeroizing::new("swordfish".into()),
        };
        let clear = AccountRequest::ClearRemotePassword {
            login_password: Zeroizing::new("hunter2".into()),
        };
        for shown in [format!("{set:?}"), format!("{clear:?}")] {
            assert!(!shown.contains("hunter2"), "{shown}");
            assert!(!shown.contains("swordfish"), "{shown}");
        }
        assert_eq!(
            format!("{clear:?}"),
            "ClearRemotePassword { login_password: <redacted> }"
        );
    }
}
