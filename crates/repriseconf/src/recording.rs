//! `[recording]`: reprise-record's settings, each key described in config.example.toml.
//! An unknown key is let through.

use crate::config::read::within;
use crate::remote::EncoderChoice;
use serde::de::Error;
use serde::{Deserialize, Deserializer};

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Codec {
        H264 = "h264",
        H265 = "h265",
        Av1 = "av1",
    }
}

impl Codec {
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265",
            Codec::Av1 => "AV1",
        }
    }

    pub fn software_name(self) -> &'static str {
        match self {
            Codec::H264 => "x264",
            Codec::H265 => "x265",
            Codec::Av1 => "SVT-AV1",
        }
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum RateMode {
        /// A constant quality, the bitrate following the picture.
        Quality = "quality",
        Average = "average",
        /// A bitrate held through each second, frames repeated on a still screen.
        Constant = "constant",
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum AudioCodec {
        Aac = "aac",
        Opus = "opus",
        Flac = "flac",
    }
}

impl AudioCodec {
    pub fn label(self) -> &'static str {
        match self {
            AudioCodec::Aac => "AAC",
            AudioCodec::Opus => "Opus",
            AudioCodec::Flac => "FLAC",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Recording {
    pub codec: Codec,
    /// Never [`EncoderChoice::None`].
    #[serde(deserialize_with = "encoder")]
    pub encoder: EncoderChoice,
    pub rate: RateMode,
    /// 1..100, for [`RateMode::Quality`].
    #[serde(deserialize_with = "within::<1, 100, _, _>")]
    pub quality: u8,
    /// kbit/s, for [`RateMode::Average`] and [`RateMode::Constant`].
    #[serde(deserialize_with = "within::<500, 100_000, _, _>")]
    pub bitrate: u32,
    /// The most frames a second; 0 at the screen's refresh rate.
    #[serde(deserialize_with = "within::<0, 240, _, _>")]
    pub frame_rate: u32,
    /// Seconds from one keyframe to the next.
    #[serde(deserialize_with = "within::<1, 60, _, _>")]
    pub keyframe_interval: u32,
    pub audio_codec: AudioCodec,
    /// kbit/s, for AAC and Opus.
    #[serde(deserialize_with = "within::<32, 512, _, _>")]
    pub audio_bitrate: u32,
    /// Opus at a variable bitrate.
    pub audio_vbr: bool,
    #[serde(deserialize_with = "within::<0, 12, _, _>")]
    pub flac_compression: u8,
}

/// The line `reprise-record` writes to stderr once its file is started with the first picture.
pub const STARTED: &str = "the first picture came";

/// The line `reprise-record` writes to stderr as it closes its file. Reprise then waits for it
/// though it looks idle, as it does in a sync on a FUSE folder.
pub const CLOSING: &str = "closing the file";

/// The line `reprise-record` writes to stderr when its file has no sound: none was asked for, or
/// none came.
pub const SILENT: &str = "the file has no sound";

/// Begins the line on `reprise-record`'s stderr that the person is shown: why it failed or ended
/// early, or what a saved recording lacks. Its threads may log after that line.
pub const REASON: &str = "for the person: ";

/// The quality that codes H.264 at x264's CRF 23 and the hardware encoders' QP 24.
pub const DEFAULT_QUALITY: u8 = 55;

impl Default for Recording {
    fn default() -> Self {
        Recording {
            codec: Codec::H264,
            encoder: EncoderChoice::Auto,
            rate: RateMode::Quality,
            quality: DEFAULT_QUALITY,
            bitrate: 8000,
            frame_rate: 0,
            keyframe_interval: 4,
            audio_codec: AudioCodec::Aac,
            audio_bitrate: 160,
            audio_vbr: true,
            flac_compression: 5,
        }
    }
}

fn encoder<'de, D: Deserializer<'de>>(d: D) -> Result<EncoderChoice, D::Error> {
    match EncoderChoice::deserialize(d)? {
        EncoderChoice::None => Err(D::Error::custom("a recording needs an encoder")),
        e => Ok(e),
    }
}

/// What `reprise-record --probe` found: the encoders that code each codec and the audio codecs
/// the MP4 muxer takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probed {
    pub video: Vec<(Codec, EncoderChoice)>,
    pub audio: Vec<AudioCodec>,
}

impl Probed {
    /// One line a find: `video h264 vaapi`, `audio opus`.
    pub fn to_text(&self) -> String {
        let video = (self.video.iter()).map(|(c, e)| format!("video {} {}\n", c.name(), e.name()));
        let audio = (self.audio.iter()).map(|a| format!("audio {}\n", a.name()));
        video.chain(audio).collect()
    }

    /// What [`Probed::to_text`] wrote; a line it does not know is skipped.
    pub fn parse(text: &str) -> Probed {
        let mut probed = Probed::default();
        for line in text.lines() {
            match line.split_whitespace().collect::<Vec<_>>()[..] {
                ["video", codec, encoder] => {
                    let encoder =
                        EncoderChoice::named(encoder).filter(|&e| e != EncoderChoice::None);
                    if let (Some(c), Some(e)) = (Codec::named(codec), encoder) {
                        probed.video.push((c, e));
                    }
                }
                ["audio", codec] => probed.audio.extend(AudioCodec::named(codec)),
                _ => {}
            }
        }
        probed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_text_reads_back_what_it_wrote() {
        let p = Probed {
            video: vec![(Codec::H264, EncoderChoice::Vaapi), (Codec::Av1, EncoderChoice::Software)],
            audio: vec![AudioCodec::Aac, AudioCodec::Flac],
        };
        assert_eq!(p.to_text(), "video h264 vaapi\nvideo av1 software\naudio aac\naudio flac\n");
        assert_eq!(Probed::parse(&p.to_text()), p);
        let noisy = Probed::parse("video vp9 vaapi\nvideo h264 none\nnoise\naudio opus\n");
        assert_eq!(noisy, Probed { video: vec![], audio: vec![AudioCodec::Opus] });
    }
}
