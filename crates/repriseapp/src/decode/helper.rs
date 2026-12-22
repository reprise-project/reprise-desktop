//! Formats decoded in reprise-decode, a confined process of its own: a decoder's crash, abort or
//! runaway allocation costs that process and never the program. An abort or a kill reads as
//! [`Unread::TooLarge`]; a crash, or an abort after a panic, as [`Unread::Unreadable`].

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use reprise_decode_protocol::client::{self, NoPicture, SLACK};
use reprise_decode_protocol::{Format, Limits, PROGRAM, Picture, Request};
use repriseconfine::helper;
use reprisefs::icc::Embedded;

use super::{
    Budget, Decoded, HELPER_TIME_LIMIT, ImageDecoder, Unread, fit_buffer, is_avif, is_heic, is_jxl,
};

/// One format through reprise-decode, the picture fitted here.
pub struct HelperDecoder {
    format: Format,
    helper: Result<PathBuf, String>,
    deadline: Duration,
    /// How long past `deadline` reprise-decode is killed.
    slack: Duration,
}

impl HelperDecoder {
    /// JPEG XL's first frame, by reprise-decode beside this program or in /usr/bin, under
    /// [`HELPER_TIME_LIMIT`].
    pub fn jxl() -> HelperDecoder {
        HelperDecoder::installed(Format::Jxl, HELPER_TIME_LIMIT)
    }

    /// An AVIF's first picture, found and limited as [`HelperDecoder::jxl`].
    pub fn avif() -> HelperDecoder {
        HelperDecoder::installed(Format::Avif, HELPER_TIME_LIMIT)
    }

    /// A HEIC's first picture, found and limited as [`HelperDecoder::jxl`];
    /// [`Unread::NoDecoder`] without libde265.
    pub fn heic() -> HelperDecoder {
        HelperDecoder::installed(Format::Heic, HELPER_TIME_LIMIT)
    }

    /// `format` by the reprise-decode beside this program or in /usr/bin, under `deadline`.
    pub fn installed(format: Format, deadline: Duration) -> HelperDecoder {
        HelperDecoder::new(format, helper::find(PROGRAM), deadline)
    }

    /// `format` by the reprise-decode at `path`.
    pub fn at(format: Format, path: PathBuf) -> HelperDecoder {
        HelperDecoder::new(format, Ok(path), HELPER_TIME_LIMIT)
    }

    pub(crate) fn new(
        format: Format,
        helper: Result<PathBuf, String>,
        deadline: Duration,
    ) -> HelperDecoder {
        HelperDecoder {
            format,
            helper,
            deadline,
            slack: SLACK,
        }
    }

    fn name(&self) -> &'static str {
        match self.format {
            Format::Jxl => "JPEG XL",
            Format::Avif => "AVIF",
            Format::Heic => "HEIC",
            Format::Photo => "TIFF, WebP or GIF",
        }
    }

    /// [`ImageDecoder::decode`] of open file `f`, streamed to reprise-decode rather than read in
    /// here; a file past `budget.file` is refused unread.
    pub fn decode_file(
        &self,
        mut f: std::fs::File,
        max: (u32, u32),
        budget: Budget,
    ) -> Result<Decoded, Unread> {
        let len = f.metadata().map_err(|_| Unread::Unreadable)?.len();
        if len > budget.file {
            return Err(Unread::TooLarge);
        }
        let mut head = Vec::new();
        (&mut f)
            .take(HEAD.min(len))
            .read_to_end(&mut head)
            .map_err(|_| Unread::Unreadable)?;
        if too_large(&head, budget) {
            return Err(Unread::TooLarge);
        }
        let p = self.picture(head.as_slice().chain(f), len, budget)?;
        fitted(p, max)
    }

    /// The `len` bytes of `file` decoded by reprise-decode under `budget`.
    fn picture(&self, file: impl Read, len: u64, budget: Budget) -> Result<Picture, Unread> {
        let name = self.name();
        let path = self.helper.as_ref().map_err(|why| {
            log::warn!("{name} not decoded: {why}");
            Unread::Unreadable
        })?;
        let limits = Limits {
            file: budget.file.max(len),
            pixels: budget.pixels,
            deadline: self.deadline,
        };
        let request = Request {
            format: self.format,
            len,
        };
        let kill_after = self.deadline + self.slack;
        client::decode(path, request, file, limits, kill_after, &|| false).map_err(|no| match no {
            NoPicture::NoDecoder => Unread::NoDecoder,
            NoPicture::TooLarge(why) => {
                log::debug!("{name}: {why}");
                Unread::TooLarge
            }
            NoPicture::Unreadable(why) => {
                log::debug!("{name}: {why}");
                Unread::Unreadable
            }
            NoPicture::Broken(why) => {
                log::warn!("{name} not decoded: {why}");
                Unread::Unreadable
            }
        })
    }
}

impl ImageDecoder for HelperDecoder {
    fn probe(&self, bytes: &[u8]) -> bool {
        match self.format {
            Format::Jxl => is_jxl(bytes),
            Format::Avif => is_avif(bytes),
            Format::Heic => is_heic(bytes),
            // The programs read these with the image crate ([`super::ImageCrateDecoder`]).
            Format::Photo => false,
        }
    }

    /// A header past `budget` is refused here, before reprise-decode starts.
    fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread> {
        if too_large(bytes, budget) {
            return Err(Unread::TooLarge);
        }
        let p = self.picture(bytes, bytes.len() as u64, budget)?;
        fitted(p, max)
    }
}

fn fitted(p: Picture, max: (u32, u32)) -> Result<Decoded, Unread> {
    let img = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(p.width, p.height, p.rgba())
        .ok_or(Unread::Unreadable)?;
    let (fw, fh) = reprisekit::raster::fit_size(p.width, p.height, max);
    Ok(Decoded {
        canvas: fit_buffer(&img, fw, fh),
        width: p.width,
        height: p.height,
        profile: Embedded::of(p.profile),
    })
}

/// The bytes of a file [`HelperDecoder::decode_file`] reads first to find its size header in.
const HEAD: u64 = 64 << 10;

/// Whether the picture `head` starts states more pixels than `budget`.
fn too_large(head: &[u8], budget: Budget) -> bool {
    reprisefs::imagesize::dimensions(head)
        .is_some_and(|(w, h)| u64::from(w) * u64::from(h) * 4 > budget.pixels)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Decoders;
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// A reprise-decode stand-in running `body` after it has read its request.
    pub(crate) fn fake(dir: &Path, body: &str) -> HelperDecoder {
        HelperDecoder::new(Format::Jxl, Ok(fake_at(dir, body)), Duration::from_secs(30))
    }

    pub(crate) fn fake_at(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("reprise-decode");
        // A 1-byte core limit skips the core dump handler; a limit of 0 still runs it.
        let script = format!("#!/bin/sh\nprlimit --core=1 --pid $$\ncat >/dev/null\n{body}\n");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    const FILE: &[u8] = &[0xff, 0x0a, 0, 0];

    fn decode(d: &HelperDecoder) -> Result<Decoded, Unread> {
        d.decode(FILE, (96, 96), Budget::THUMBNAIL)
    }

    #[test]
    fn a_picture_reply_is_fitted_here() {
        let dir = tempfile::tempdir().unwrap();
        // 2x1: opaque red, then transparent blue.
        let reply = r"\000\002\000\000\000\001\000\000\000\377\000\000\377\000\000\377\000";
        let d = fake(dir.path(), &format!("printf '{reply}'"));
        let full = decode(&d).unwrap();
        assert_eq!((full.width, full.height), (2, 1));
        assert_eq!(full.canvas.get(0, 0), 0xffff_0000);
        let fitted = d.decode(FILE, (1, 1), Budget::THUMBNAIL).unwrap();
        assert_eq!((fitted.width, fitted.canvas.width), (2, 1));
        assert_eq!(fitted.canvas.get(0, 0), 0x8080_0000);
    }

    #[test]
    fn a_picture_reply_in_a_profile_brings_it_and_one_whose_header_is_wrong_is_unfit() {
        let dir = tempfile::tempdir().unwrap();
        let mut icc = [&132u32.to_be_bytes()[..], &[7; 128]].concat();
        icc[16..20].copy_from_slice(b"RGB ");
        icc[36..40].copy_from_slice(b"acsp");
        let px = [255, 0, 0, 255];
        let reply = |icc: &[u8]| {
            let mut out = Vec::new();
            reprise_decode_protocol::write_picture(&mut out, 1, 1, &px, Some(icc)).unwrap();
            let file = dir.path().join("reply");
            std::fs::write(&file, out).unwrap();
            decode(&fake(dir.path(), &format!("cat {}", file.display()))).unwrap()
        };
        let got = reply(&icc);
        assert_eq!(got.profile.rgb(), Some(&icc[..]));
        assert_eq!(got.canvas.get(0, 0), 0xffff_0000);
        assert_eq!(reply(&icc[..131]).profile, Embedded::Unfit);
    }

    #[test]
    fn the_helper_gets_its_limits_and_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reprise-decode");
        let seen = dir.path().join("seen");
        let script = format!(
            "#!/bin/sh\necho \"$@\" > '{0}'\nhead -c 10 | od -An -tu1 >> '{0}'\nprintf '\\001'\n",
            seen.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let d = HelperDecoder::new(Format::Jxl, Ok(path), HELPER_TIME_LIMIT);
        assert_eq!(decode(&d).err(), Some(Unread::TooLarge));
        let seen = std::fs::read_to_string(&seen).unwrap();
        let mut lines = seen.lines();
        let b = Budget::THUMBNAIL;
        assert_eq!(
            lines.next(),
            Some(format!("--file {} --pixels {} --deadline 60", b.file, b.pixels).as_str())
        );
        let head: Vec<&str> = lines.flat_map(str::split_whitespace).collect();
        assert_eq!(head, ["1", "1", "4", "0", "0", "0", "0", "0", "0", "0"]);
    }

    #[test]
    fn a_heic_asks_for_its_library_and_says_when_it_is_missing() {
        const HEIC: &[u8] = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        let dir = tempfile::tempdir().unwrap();
        let body = r#"for last; do :; done; [ "$last" = --hevc ] && printf '\004'"#;
        let mut viewer = Decoders { list: Vec::new() };
        viewer.register(Box::new(HelperDecoder::at(
            Format::Heic,
            fake_at(dir.path(), body),
        )));
        let got = viewer.decode(HEIC, (96, 96), Budget::THUMBNAIL);
        assert_eq!(got.err(), Some(Unread::NoDecoder));
    }

    #[test]
    fn a_helper_that_aborts_or_is_killed_reads_as_too_large() {
        let dir = tempfile::tempdir().unwrap();
        for signal in ["ABRT", "KILL"] {
            let d = fake(dir.path(), &format!("kill -{signal} $$"));
            assert_eq!(decode(&d).err(), Some(Unread::TooLarge), "{signal}");
        }
    }

    #[test]
    fn a_helper_that_aborts_after_a_panic_reads_as_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let panic = "echo \"thread 'main' panicked at src/lib.rs:1:1:\" >&2; \
                     echo 'panic in a function that cannot unwind' >&2; kill -ABRT $$";
        let d = fake(dir.path(), panic);
        assert_eq!(decode(&d).err(), Some(Unread::Unreadable));
    }

    #[test]
    fn a_broken_or_missing_helper_reads_as_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        for body in [
            "exit 0",
            "exit 127",
            "printf '\\002cut short'",
            "printf '\\003another version'",
            "printf '\\011'",
            "printf '\\000\\001\\000\\000\\000\\001\\000\\000\\000\\377'",
            "kill -SYS $$",
            "kill -SEGV $$",
            "kill -BUS $$",
            "kill -XCPU $$",
        ] {
            let d = fake(dir.path(), body);
            assert_eq!(decode(&d).err(), Some(Unread::Unreadable), "{body}");
        }
        let missing = dir.path().join("none");
        let d = HelperDecoder::new(Format::Jxl, Ok(missing), HELPER_TIME_LIMIT);
        assert_eq!(decode(&d).err(), Some(Unread::Unreadable));
        let unfound = HelperDecoder::new(
            Format::Jxl,
            Err("no reprise-decode".into()),
            HELPER_TIME_LIMIT,
        );
        assert_eq!(decode(&unfound).err(), Some(Unread::Unreadable));
    }

    #[test]
    fn a_helper_past_its_deadline_is_killed_and_reads_as_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reprise-decode");
        std::fs::write(&path, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let d = HelperDecoder {
            slack: Duration::from_millis(200),
            ..HelperDecoder::new(Format::Jxl, Ok(path), Duration::ZERO)
        };
        let start = std::time::Instant::now();
        assert_eq!(decode(&d).err(), Some(Unread::Unreadable));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_file_is_streamed_to_the_helper_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reprise-decode");
        let seen = dir.path().join("seen");
        let script = format!(
            "#!/bin/sh\nhead -c 10 >/dev/null\ncat > '{}'\nprintf '\\001'\n",
            seen.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let file: Vec<u8> = [0xff, 0x0a]
            .into_iter()
            .chain((0..200_000u32).map(|i| i as u8))
            .collect();
        let src = dir.path().join("a.jxl");
        std::fs::write(&src, &file).unwrap();
        let d = HelperDecoder::at(Format::Jxl, path);
        let open = || std::fs::File::open(&src).unwrap();
        assert_eq!(
            d.decode_file(open(), (96, 96), Budget::THUMBNAIL).err(),
            Some(Unread::TooLarge)
        );
        assert!(
            std::fs::read(&seen).unwrap() == file,
            "the file as it is on disk"
        );
        let small = Budget {
            file: file.len() as u64 - 1,
            ..Budget::THUMBNAIL
        };
        std::fs::remove_file(&seen).unwrap();
        assert_eq!(
            d.decode_file(open(), (96, 96), small).err(),
            Some(Unread::TooLarge)
        );
        assert!(!seen.exists(), "a file past the budget is not sent");
    }

    #[test]
    fn a_header_past_the_budget_is_refused_without_the_helper() {
        // A codestream whose SizeHeader claims 20000x20000 (the 18-bit height form, ratio 1:1).
        let big = [0xff, 0x0a, 0xfc, 0x70, 0x22, 0x01];
        assert_eq!(
            reprisefs::imagesize::dimensions(&big),
            Some((20_000, 20_000))
        );
        let d = HelperDecoder::new(Format::Jxl, Err("never run".into()), HELPER_TIME_LIMIT);
        assert!(d.probe(&big));
        assert_eq!(
            d.decode(&big, (96, 96), Budget::THUMBNAIL).err(),
            Some(Unread::TooLarge)
        );
    }
}
