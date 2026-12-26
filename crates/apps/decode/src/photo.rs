//! The formats the image crate reads: TIFF, WebP, GIF, PNG, JPEG and BMP.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageError, ImageFormat, ImageReader};

use crate::{Refused, Rgba};

/// Refused past `pixel_bytes` of RGBA. The image crate takes no deadline: the process's CPU limit
/// ends a decode that runs past it.
pub fn first_frame(bytes: &[u8], pixel_bytes: u64) -> Result<Rgba, Refused> {
    std::panic::catch_unwind(|| decode(bytes, pixel_bytes)).unwrap_or(Err(Refused::Broken))
}

fn decode(bytes: &[u8], pixel_bytes: u64) -> Result<Rgba, Refused> {
    let format = (image::guess_format(bytes).ok())
        .filter(|f| {
            use ImageFormat::{Bmp, Gif, Jpeg, Png, Tiff, WebP};
            matches!(f, Tiff | WebP | Gif | Png | Jpeg | Bmp)
        })
        .ok_or(Refused::Broken)?;
    let mut decoder =
        ImageReader::with_format(Cursor::new(bytes), format).into_decoder().map_err(refused)?;
    let (width, height) = decoder.dimensions();
    if (u64::from(width) * u64::from(height)).saturating_mul(4) > pixel_bytes {
        return Err(Refused::Size);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let mut picture = DynamicImage::from_decoder(decoder).map_err(refused)?;
    picture.apply_orientation(orientation);
    let picture = picture.into_rgba8();
    Ok(Rgba { width: picture.width(), height: picture.height(), px: picture.into_raw(), profile })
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

    fn picture(format: ImageFormat) -> Vec<u8> {
        let px = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let mut out = Cursor::new(Vec::new());
        px.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn each_format_gives_its_picture() {
        use ImageFormat::{Bmp, Gif, Png, Tiff, WebP};
        for format in [Tiff, WebP, Gif, Png, Bmp] {
            let file = picture(format);
            let p = first_frame(&file, 8).unwrap();
            assert_eq!((p.width, p.height), (2, 1), "{format:?}");
            assert_eq!(p.px, [255, 0, 0, 255, 0, 0, 255, 255], "{format:?}");
            let small = first_frame(&file, 7).err();
            assert_eq!(small, Some(Refused::Size), "{format:?}");
            let cut = first_frame(&file[..file.len() / 2], 8).err();
            assert_eq!(cut, Some(Refused::Broken), "{format:?}");
        }
    }
}
