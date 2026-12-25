//! `[remote_desktop]`: reprise-rdp's settings, each key described in config.example.toml.
//! An unknown key is let through.

use crate::config::read::{one_of, within};
use crate::recording::Codec;
use serde::{Deserialize, Deserializer};

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Quality {
        Speed = "speed",
        Balanced = "balanced",
        Sharp = "sharp",
    }
}

impl Quality {
    /// The H.264 constant quantizer the encoder runs at.
    pub fn qp(self) -> u8 {
        match self {
            Quality::Speed => 30,
            Quality::Balanced => 25,
            Quality::Sharp => 21,
        }
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum EncoderChoice {
        /// The first H.264 encoder that works: VA-API, NVENC, Vulkan, then x264.
        Auto = "auto",
        Vaapi = "vaapi",
        Nvenc = "nvenc",
        Vulkan = "vulkan",
        /// x264 on the CPU.
        Software = "software",
        /// RemoteFX bitmaps, no H.264.
        None = "none",
    }
}

impl EncoderChoice {
    /// The encoder coding `codec`, as a status names it; None for `auto` and `none`.
    pub fn label(self, codec: Codec) -> Option<&'static str> {
        use Codec::*;
        Some(match (self, codec) {
            (EncoderChoice::Vaapi, H264) => "VA-API H.264",
            (EncoderChoice::Vaapi, H265) => "VA-API H.265",
            (EncoderChoice::Vaapi, Av1) => "VA-API AV1",
            (EncoderChoice::Nvenc, H264) => "NVENC H.264",
            (EncoderChoice::Nvenc, H265) => "NVENC H.265",
            (EncoderChoice::Nvenc, Av1) => "NVENC AV1",
            (EncoderChoice::Vulkan, H264) => "Vulkan H.264",
            (EncoderChoice::Vulkan, H265) => "Vulkan H.265",
            (EncoderChoice::Vulkan, Av1) => "Vulkan AV1",
            (EncoderChoice::Software, H264) => "Software H.264",
            (EncoderChoice::Software, H265) => "Software H.265",
            (EncoderChoice::Software, Av1) => "Software AV1",
            (EncoderChoice::Auto | EncoderChoice::None, _) => return None,
        })
    }

    /// The status while `using` codes `codec` for this choice, naming the chosen encoder it
    /// stands in for: "VA-API AV1 (NVENC unavailable)".
    pub fn status(self, using: EncoderChoice, codec: Codec) -> String {
        let label = using.label(codec).unwrap_or_default();
        let chosen = match self {
            EncoderChoice::Vaapi => "VA-API",
            EncoderChoice::Nvenc => "NVENC",
            EncoderChoice::Vulkan => "Vulkan",
            EncoderChoice::Software => codec.software_name(),
            EncoderChoice::Auto | EncoderChoice::None => return label.into(),
        };
        if self == using { label.into() } else { format!("{label} ({chosen} unavailable)") }
    }
}

reprisexdg::names! {
    /// What this computer's own screen does while a computer is connected.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum LaptopScreen {
        /// It goes on showing the session.
        Show = "show",
        /// It shows the lock, and the viewer works on screens sized to its window.
        #[default]
        Lock = "lock",
    }
}

reprisexdg::names! {
    /// What a computer logging in does to those already connected.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum SecondClient {
        #[default]
        Join = "join",
        Replace = "replace",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct RemoteDesktop {
    #[serde(deserialize_with = "within::<1, 65535, _, _>")]
    pub port: u16,
    pub quality: Quality,
    /// 30, 60, 120 or 144.
    #[serde(deserialize_with = "frame_rate")]
    pub frame_rate: u32,
    pub encoder: EncoderChoice,
    pub sound: bool,
    /// 1 to 16 connected at once.
    #[serde(deserialize_with = "within::<1, 16, _, _>")]
    pub max_viewers: usize,
    pub lock_on_leave: bool,
    /// Seconds, 0 to 60, the lock waits when the last viewer left because the screen it showed
    /// went; 0 locks at once.
    #[serde(deserialize_with = "within::<0, 60, _, _>")]
    pub lock_grace_s: u32,
    /// Whether the compositor borders what the server captures; `[privacy] capture_border` off
    /// turns it off as well.
    pub capture_border: bool,
    pub laptop_screen: LaptopScreen,
    pub second_client: SecondClient,
    /// AVC444 codes each view on its own encoder and merges the two streams; off codes both on
    /// one encoder.
    pub avc444_split_encoders: bool,
    /// Whether TLS also offers X25519 and P-256 key exchange, for clients without P-384.
    pub allow_256_bit_key_exchange: bool,
}

impl Default for RemoteDesktop {
    fn default() -> Self {
        RemoteDesktop {
            port: 3389,
            quality: Quality::Balanced,
            frame_rate: 60,
            encoder: EncoderChoice::Auto,
            sound: true,
            max_viewers: 4,
            lock_on_leave: true,
            lock_grace_s: 5,
            capture_border: false,
            laptop_screen: LaptopScreen::Lock,
            second_client: SecondClient::Join,
            avc444_split_encoders: true,
            allow_256_bit_key_exchange: false,
        }
    }
}

fn frame_rate<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    one_of(d, &[30, 60, 120, 144])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_encoder_names_the_one_chosen_for_the_codec() {
        use EncoderChoice::*;
        assert_eq!(Nvenc.status(Vaapi, Codec::Av1), "VA-API AV1 (NVENC unavailable)");
        assert_eq!(Software.status(Vaapi, Codec::Av1), "VA-API AV1 (SVT-AV1 unavailable)");
        assert_eq!(Auto.status(Software, Codec::H265), "Software H.265");
        assert_eq!(Vulkan.status(Vulkan, Codec::H264), "Vulkan H.264");
        assert!(Auto.label(Codec::Av1).is_none());
    }
}
