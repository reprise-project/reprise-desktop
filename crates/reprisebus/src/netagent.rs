//! reprise-netagent, NetworkManager's secret agent for one logind session.

/// The session bus name of the reprise-netagent serving logind session `session`, which is also
/// its agent identifier with NetworkManager. None for an id with a byte other than a letter or
/// digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("reprise.netagent.session{session}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_session_has_its_own_name() {
        assert_eq!(
            super::name("3").as_deref(),
            Some("reprise.netagent.session3")
        );
        assert_eq!(
            super::name("c2").as_deref(),
            Some("reprise.netagent.sessionc2")
        );
        assert_eq!(super::name(""), None);
        assert_eq!(super::name("3.x"), None);
    }
}
