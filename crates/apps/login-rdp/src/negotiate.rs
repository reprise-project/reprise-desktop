//! The X.224 Connection Request read before the acceptor starts, and the security protocol
//! chosen from it.

use ironrdp_pdu::nego::{ConnectionRequest, NegoRequestData, SecurityProtocol};
use ironrdp_pdu::x224::X224;

/// Characters of the typed name, with its `DOMAIN\`, that a client may keep in its cookie.
const COOKIE_CHARS: usize = 9;

/// The protocols the client offers and its `Cookie: mstshash=`, as sent.
pub fn peek_request(bytes: &[u8]) -> Option<(SecurityProtocol, Option<String>)> {
    let request = ironrdp_core::decode::<X224<ConnectionRequest>>(bytes).ok()?.0;
    let cookie = match request.nego_data {
        Some(NegoRequestData::Cookie(cookie)) => Some(cookie.0),
        _ => None,
    };
    Some((request.protocol, cookie))
}

/// NLA when the client offers it and its cookie names a user with a Remote Desktop password
/// (or there is no cookie and such a user exists); else TLS; else NLA when such a user exists.
pub fn choose_protocol(
    offered: SecurityProtocol,
    cookie: Option<&str>,
    host: &str,
    nla_users: &[String],
) -> Option<SecurityProtocol> {
    let nla = if offered.contains(SecurityProtocol::HYBRID_EX) {
        Some(SecurityProtocol::HYBRID_EX)
    } else if offered.contains(SecurityProtocol::HYBRID) {
        Some(SecurityProtocol::HYBRID)
    } else {
        None
    };
    let any = !nla_users.is_empty();
    let named = match cookie {
        Some(cookie) => names_a_user(cookie, host, nla_users),
        None => any,
    };
    match nla {
        Some(nla) if named => Some(nla),
        _ if offered.contains(SecurityProtocol::SSL) => Some(SecurityProtocol::SSL),
        Some(nla) if any => Some(nla),
        _ => None,
    }
}

/// The cookie is one of `users`, or was cut to the start of one or to a start of this
/// computer's name, which hides the user.
fn names_a_user(cookie: &str, host: &str, users: &[String]) -> bool {
    let typed = cookie.to_ascii_lowercase();
    let name = repriselogin::account_name(&typed);
    // An `@` ends the name, so the cut fell behind it.
    let cut = typed.chars().count() == COOKIE_CHARS && !typed.contains('@');
    let of_host = cut && !typed.contains('\\') && host.to_ascii_lowercase().starts_with(&typed);
    users.iter().any(|u| of_host || u == name || cut && u.starts_with(name))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ironrdp_pdu::nego::{Cookie, RequestFlags};

    pub(crate) const SSL: SecurityProtocol = SecurityProtocol::SSL;
    const HYBRID: SecurityProtocol = SecurityProtocol::HYBRID;
    const HYBRID_EX: SecurityProtocol = SecurityProtocol::HYBRID_EX;

    #[test]
    fn protocol_choice_follows_the_cookie_and_the_nla_users() {
        let n: Vec<String> = vec!["anna".into(), "annabella".into(), "averylongname".into()];
        let mut ambiguous = n.clone();
        ambiguous.push("averylongother".into());
        let none: Vec<String> = Vec::new();
        let cases: [(_, _, &[String], _); 20] = [
            (SSL | HYBRID | HYBRID_EX, Some("anna"), &n, Some(HYBRID_EX)),
            (SSL | HYBRID, Some("bert"), &n, Some(SSL)),
            (SSL | HYBRID, None, &n, Some(HYBRID)),
            (SSL | HYBRID, None, &none, Some(SSL)),
            (HYBRID, Some("bert"), &n, Some(HYBRID)),
            (HYBRID, Some("bert"), &none, None),
            (SecurityProtocol::empty(), None, &n, None),
            (SSL | HYBRID, Some("averylong"), &n, Some(HYBRID)),
            (SSL | HYBRID, Some("averylong"), &ambiguous, Some(HYBRID)),
            (SSL | HYBRID, Some("averylong"), &none, Some(SSL)),
            (SSL | HYBRID, Some("Anna"), &n, Some(HYBRID)),
            (SSL | HYBRID, Some("ann"), &n, Some(SSL)),
            (SSL | HYBRID, Some("DOM\\anna"), &n, Some(HYBRID)),
            (SSL | HYBRID, Some("anna@dom"), &n, Some(HYBRID)),
            // The next three as a client that cuts its cookie sent them on 2026-12-28.
            (SSL | HYBRID | HYBRID_EX, Some("REPRISEPC"), &n, Some(HYBRID_EX)),
            (SSL | HYBRID | HYBRID_EX, Some("PC1\\annab"), &n, Some(HYBRID_EX)),
            (SSL | HYBRID | HYBRID_EX, Some(".\\anna"), &n, Some(HYBRID_EX)),
            (SSL | HYBRID, Some("REPRISEPC"), &none, Some(SSL)),
            (SSL | HYBRID, Some("OTHERPC12"), &n, Some(SSL)),
            (SSL | HYBRID, Some("ann@repri"), &n, Some(SSL)),
        ];
        for (offered, cookie, users, want) in cases {
            let (offered, sent) = peek_request(&request(offered, cookie)).unwrap();
            assert_eq!(
                choose_protocol(offered, sent.as_deref(), "ReprisePC.lan", users),
                want,
                "{offered:?} with cookie {cookie:?} and users {users:?}"
            );
        }
    }

    pub(crate) fn request(protocol: SecurityProtocol, cookie: Option<&str>) -> Vec<u8> {
        ironrdp_core::encode_vec(&X224(ConnectionRequest {
            nego_data: cookie.map(|c| NegoRequestData::Cookie(Cookie(c.into()))),
            flags: RequestFlags::empty(),
            protocol,
            correlation_info: None,
        }))
        .unwrap()
    }
}
