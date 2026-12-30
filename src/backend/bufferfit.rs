//! Whether the rows that a program names for a graphics buffer lie inside its memory. Mesa's
//! software renderer does not compare a row with its stride, and Smithay checks the end of the
//! first plane only.

use rustix::fs::{OFlags, SeekFrom, fcntl_getfl, seek};
use smithay::backend::allocator::{Buffer, Fourcc, Modifier, dmabuf::Dmabuf, format::get_bpp};

/// The bytes of one block of `plane`, and how many pixels it is wide and high. None for a plane
/// that the format does not have, and for a format that this table does not know.
fn block(format: Fourcc, plane: usize) -> Option<(u64, u64, u64)> {
    use Fourcc::{
        Ayuv, Nv12, Nv15, Nv16, Nv21, Nv24, Nv42, Nv61, P010, P012, P016, P210, Uyvy, Vyuy,
        Xyuv8888, Y210, Y212, Y216, Y410, Y412, Y416, Yuv410, Yuv411, Yuv420, Yuv422, Yuv444, Yuyv,
        Yvu410, Yvu411, Yvu420, Yvu422, Yvu444, Yvyu,
    };
    Some(match (format, plane) {
        (Nv12 | Nv21 | Nv16 | Nv61 | Nv24 | Nv42, 0) => (1, 1, 1),
        (Nv12 | Nv21, 1) => (2, 2, 2),
        (Nv16 | Nv61, 1) => (2, 2, 1),
        (Nv24 | Nv42, 1) => (2, 1, 1),
        (Nv15, 0) => (5, 4, 1),
        (Nv15, 1) => (5, 4, 2),
        (P010 | P012 | P016 | P210, 0) => (2, 1, 1),
        (P010 | P012 | P016, 1) => (4, 2, 2),
        (P210, 1) => (4, 2, 1),
        (Yuv410 | Yvu410 | Yuv411 | Yvu411 | Yuv420 | Yvu420 | Yuv422 | Yvu422, 0) => (1, 1, 1),
        (Yuv410 | Yvu410, 1 | 2) => (1, 4, 4),
        (Yuv411 | Yvu411, 1 | 2) => (1, 4, 1),
        (Yuv420 | Yvu420, 1 | 2) => (1, 2, 2),
        (Yuv422 | Yvu422, 1 | 2) => (1, 2, 1),
        (Yuv444 | Yvu444, 0..=2) => (1, 1, 1),
        (Yuyv | Yvyu | Uyvy | Vyuy, 0) => (4, 2, 1),
        (Y210 | Y212 | Y216, 0) => (8, 2, 1),
        (Ayuv | Xyuv8888 | Y410, 0) => (4, 1, 1),
        (Y412 | Y416, 0) => (8, 1, 1),
        (_, 0) => (get_bpp(format)? as u64 / 8, 1, 1),
        _ => return None,
    })
}

/// True on a GPU for a layout that is tiled or not named, whose rows only its driver can tell.
pub(super) fn fits(dmabuf: &Dmabuf, software: bool) -> bool {
    let format = dmabuf.format();
    if !software && format.modifier != Modifier::Linear {
        return true;
    }
    let planes = dmabuf.handles().zip(dmabuf.offsets()).zip(dmabuf.strides());
    planes.enumerate().all(|(plane, ((file, offset), stride))| {
        let Some((bytes, wide, high)) = block(format.code, plane) else {
            return !software;
        };
        let row = u64::from(dmabuf.width()).div_ceil(wide) * bytes;
        let rows = u64::from(dmabuf.height()).div_ceil(high);
        let stride = u64::from(stride);
        // A later plane's last row may end before its stride does, in a part of a larger picture.
        let end = u64::from(offset) + stride * rows.saturating_sub(1) + row;
        // Mesa may draw a file it cannot write to with the stride of an earlier buffer over it.
        let writable = |mode: OFlags| mode & OFlags::RWMODE == OFlags::RDWR;
        stride >= row
            && seek(file, SeekFrom::End(0)).is_ok_and(|size| end <= size)
            && (!software || fcntl_getfl(file).is_ok_and(writable))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
    use smithay::backend::{allocator::dmabuf::DmabufFlags, renderer::ImportDma};
    use std::sync::Arc;

    #[test]
    fn a_buffer_whose_rows_leave_its_memory_is_refused() {
        use Fourcc::{Argb8888, Nv12, P010, R8, Xrgb8888, Yuv420, Yuyv};
        const LINEAR: Modifier = Modifier::Linear;
        const PAGE: u64 = 4096;
        const NO_SIZE: u64 = u64::MAX;
        const READ_ONLY: u64 = u64::MAX - 1;
        let tiled = Modifier::I915_x_tiled;
        /// Width, height, format, modifier, planes (offset, stride), size of the file, and whether
        /// a GPU's driver and software drawing are given it.
        type Row = ((i32, i32), Fourcc, Modifier, &'static [(u32, u32)], u64, [bool; 2]);
        #[rustfmt::skip]
        let table: &[Row] = &[
            ((300, 200), Xrgb8888, LINEAR, &[(0, 1200)], 1200 * 200, [true, true]),
            ((300, 200), Argb8888, LINEAR, &[(0, 1280)], 1280 * 200, [true, true]),
            // A part cut out of a picture 400 wide.
            ((300, 200), Xrgb8888, LINEAR, &[(400, 1600)], 1600 * 200, [true, true]),
            ((300, 200), Xrgb8888, LINEAR, &[(404, 1600)], 1600 * 200, [false, false]),
            ((300, 200), Xrgb8888, LINEAR, &[(0, 1200)], 1200 * 200 - 1, [false, false]),
            ((300, 200), Xrgb8888, LINEAR, &[(0, 1200)], 0, [false, false]),
            ((300, 200), Xrgb8888, LINEAR, &[(0, 1200)], NO_SIZE, [false, false]),
            ((300, 200), Xrgb8888, LINEAR, &[(0, 1200)], READ_ONLY, [true, false]),
            ((16384, 200), Xrgb8888, LINEAR, &[(0, 1200)], 1200 * 200, [false, false]),
            ((300, 200), Xrgb8888, LINEAR, &[(0, 0)], 1200 * 200, [false, false]),
            ((1, 2), R8, LINEAR, &[(u32::MAX, u32::MAX)], PAGE, [false, false]),
            ((16384, 200), Xrgb8888, Modifier::Invalid, &[(0, 1200)], 1200 * 200, [true, false]),
            ((16384, 200), Xrgb8888, tiled, &[(0, 1200)], 1200 * 200, [true, false]),
            ((64, 64), Nv12, LINEAR, &[(0, 64), (PAGE as u32, 64)], 64 * 96, [true, true]),
            ((63, 63), Nv12, LINEAR, &[(0, 64), (PAGE as u32, 64)], 64 * 96, [true, true]),
            ((64, 64), Nv12, LINEAR, &[(0, 64), (PAGE as u32, 64)], 64 * 95, [false, false]),
            ((64, 64), Nv12, LINEAR, &[(0, 64), (PAGE as u32, 32)], 64 * 96, [false, false]),
            ((64, 64), P010, LINEAR, &[(0, 128), (2 * PAGE as u32, 128)], 128 * 96, [true, true]),
            ((64, 64), P010, LINEAR, &[(0, 128), (2 * PAGE as u32, 64)], 128 * 96, [false, false]),
            ((64, 64), Yuv420, LINEAR, &[(0, 64), (4096, 32), (5120, 32)], 64 * 96, [true, true]),
            ((64, 64), Yuv420, LINEAR, &[(0, 64), (4096, 32), (5120, 32)], 6143, [false, false]),
            ((3, 1), Yuyv, LINEAR, &[(0, 8)], 8, [true, true]),
            ((3, 1), Yuyv, LINEAR, &[(0, 6)], 8, [false, false]),
            // A plane too many.
            ((8, 8), Xrgb8888, LINEAR, &[(0, 32), (0, 32)], PAGE, [true, false]),
        ];
        for row in table {
            let &((w, h), format, modifier, planes, size, taken) = row;
            let file = match size {
                NO_SIZE => std::io::pipe().unwrap().0.into(),
                READ_ONLY => std::fs::File::open("/proc/self/exe").unwrap().into(),
                _ => {
                    let file = memfd_create("picture", MemfdFlags::CLOEXEC).unwrap();
                    ftruncate(&file, size).unwrap();
                    file
                }
            };
            let file = Arc::new(file);
            let mut buffer = Dmabuf::builder((w, h), format, modifier, DmabufFlags::empty());
            for &(offset, stride) in planes {
                buffer.add_plane(Arc::clone(&file), offset, stride);
            }
            let buffer = buffer.build().unwrap();
            assert_eq!([false, true].map(|software| fits(&buffer, software)), taken, "{row:?}");
        }
    }

    #[test]
    fn gl_the_rows_of_every_offered_format_are_known() {
        let offered = reprisefx::headless::renderer().dmabuf_formats();
        assert_ne!(offered.iter().count(), 0);
        let mut unknown: Vec<_> = offered.iter().map(|f| f.code).collect();
        // Those two have no linear layout.
        unknown.retain(|&code| {
            let tiled = matches!(code, Fourcc::Yuv420_8bit | Fourcc::Yuv420_10bit);
            !tiled && block(code, 0).is_none()
        });
        assert_eq!(unknown, []);
    }
}
