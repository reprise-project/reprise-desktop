pub const ENV: &str = "REPRISE_INTERFACE";
/// Where a compositor hands its clients the look's mode, `light` or `dark`, whatever the interface.
pub const MODE_ENV: &str = "REPRISE_MODE";

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Interface {
        #[default]
        Classic = "classic",
        Blue = "blue",
        Glass = "glass",
    }
}

impl Interface {
    pub fn from_env_value(v: Option<&str>) -> Interface {
        v.and_then(Interface::named).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_or_missing_env_value_is_classic() {
        assert_eq!(Interface::from_env_value(Some("frosted")), Interface::Classic);
        assert_eq!(Interface::from_env_value(None), Interface::Classic);
        assert_eq!(Interface::from_env_value(Some("blue")), Interface::Blue);
    }
}
