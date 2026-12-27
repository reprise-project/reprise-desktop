//! Why a change of airplane mode or of a radio was not made, in words for an error box.

use reprisebus::airplane::{Failed, Why};
use reprisekit::{ioerr, tr};

/// A line for each radio that did not turn.
pub fn why(failed: Failed) -> String {
    let radios = match failed {
        Failed::Busy => return tr!("airplane-busy"),
        Failed::Radios(radios) => radios,
    };
    let line = |(kind, why): (reprisebus::rfkill::Kind, Why)| {
        let why = match why {
            Why::Rfkill(e) => ioerr::why_ended(&e),
            Why::NetworkManager(told) => reprisebus::told_text!(told),
        };
        tr!("airplane-radio", radio = kind.name(), why = why)
    };
    radios.into_iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::{polkit::Told, rfkill::Kind};

    #[test]
    fn each_refused_radio_is_named_with_the_reason_in_words() {
        let denied = std::io::Error::from_raw_os_error(libc::EACCES);
        let refused = Failed::Radios(vec![
            (Kind::Wlan, Why::NetworkManager(Told::NotAllowed)),
            (Kind::Bluetooth, Why::Rfkill(denied)),
        ]);
        assert_eq!(
            why(refused),
            "Wi-Fi: You are not allowed to make this change.\nBluetooth: Access is denied."
        );
    }
}
