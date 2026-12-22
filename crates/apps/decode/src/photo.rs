//! The formats of photos the image crate reads and the desktop leaves to this process: TIFF, WebP
//! and GIF.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageError, ImageFormat, ImageReader};

use crate::{Refused, Rgba, heapcap};

/// The first picture of `bytes`, a TIFF, WebP or GIF by its content, refused when it states more
/// RGBA bytes than `pixel_bytes` or the decode holds more than [`crate::heap_budget`]. The image
/// crate takes no deadline: the process's CPU limit ends a decode that runs past it.
pub fn first_frame(bytes: &[u8], pixel_bytes: u64) -> Result<Rgba, Refused> {
    let heap = usize::try_from(crate::heap_budget(pixel_bytes)).unwrap_or(usize::MAX);
    let decode =
        || std::panic::catch_unwind(|| decode(bytes, pixel_bytes)).unwrap_or(Err(Refused::Broken));
    match heapcap::within(heap, decode) {
        Ok((Err(_), spent)) if spent.refused => Err(Refused::Memory),
        Ok((got, _)) => got,
        Err(heapcap::NotInstalled) => Err(Refused::Memory),
    }
}

fn decode(bytes: &[u8], pixel_bytes: u64) -> Result<Rgba, Refused> {
    let format = (image::guess_format(bytes).ok())
        .filter(|f| matches!(f, ImageFormat::Tiff | ImageFormat::WebP | ImageFormat::Gif))
        .ok_or(Refused::Broken)?;
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(refused)?;
    let (width, height) = decoder.dimensions();
    if (u64::from(width) * u64::from(height)).saturating_mul(4) > pixel_bytes {
        return Err(Refused::Size);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(refused)?;
    picture.apply_orientation(orientation);
    let picture = picture.into_rgba8();
    Ok(Rgba {
        width: picture.width(),
        height: picture.height(),
        px: picture.into_raw(),
        profile,
    })
}

fn refused(e: ImageError) -> Refused {
    match e {
        ImageError::Limits(_) => Refused::Memory,
        _ => Refused::Broken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2x1 picture, red then blue, in `format`.
    fn picture(format: ImageFormat) -> Vec<u8> {
        let px = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let mut out = Cursor::new(Vec::new());
        px.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_tiff_webp_or_gif_gives_its_picture_and_other_formats_none() {
        for format in [ImageFormat::Tiff, ImageFormat::WebP, ImageFormat::Gif] {
            let file = picture(format);
            let p = first_frame(&file, 8).unwrap();
            assert_eq!((p.width, p.height), (2, 1), "{format:?}");
            assert_eq!(p.px, [255, 0, 0, 255, 0, 0, 255, 255], "{format:?}");
            let small = first_frame(&file, 7).err();
            assert_eq!(small, Some(Refused::Size), "{format:?}");
            let cut = first_frame(&file[..file.len() / 2], 8).err();
            assert_eq!(cut, Some(Refused::Broken), "{format:?}");
        }
        let png = first_frame(&picture(ImageFormat::Png), 8).err();
        assert_eq!(png, Some(Refused::Broken), "a PNG decodes elsewhere");
    }
}
