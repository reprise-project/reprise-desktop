//! Test pictures: a `w` x `h` Adam7-interlaced 8-bit PNG, which the png encoder does not write.

/// Adam7's passes: column step and offset, row step and offset.
const PASSES: [(u32, u32, u32, u32); 7] = [
    (8, 0, 8, 0),
    (8, 4, 8, 0),
    (4, 0, 8, 4),
    (4, 2, 4, 0),
    (2, 0, 4, 2),
    (2, 1, 2, 0),
    (1, 0, 2, 1),
];

/// `pixels`, row-major with `channels` bytes each (1 grey, 3 RGB, 4 RGBA), as an interlaced PNG
/// whose passes are unfiltered in stored deflate blocks.
pub fn interlaced_png(w: u32, h: u32, channels: usize, pixels: &[u8]) -> Vec<u8> {
    let color = match channels {
        1 => 0,
        3 => 2,
        4 => 6,
        _ => panic!("{channels} channels"),
    };
    assert_eq!(pixels.len(), w as usize * h as usize * channels);
    let mut raw = Vec::new();
    for (xs, xo, ys, yo) in PASSES {
        let cols = (xo..w).step_by(xs as usize).count();
        if cols == 0 {
            continue;
        }
        for y in (yo..h).step_by(ys as usize) {
            raw.push(0);
            for x in (xo..w).step_by(xs as usize) {
                let at = (y as usize * w as usize + x as usize) * channels;
                raw.extend_from_slice(&pixels[at..at + channels]);
            }
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (i, block) in raw.chunks(0xffff).enumerate() {
        let len = block.len() as u16;
        z.push(u8::from(i + 1 == blocks));
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend((b << 16 | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        let body: Vec<u8> = kind.iter().chain(data).copied().collect();
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(&body);
        png.extend(crc(&body).to_be_bytes());
    };
    let ihdr: Vec<u8> = (w.to_be_bytes().into_iter())
        .chain(h.to_be_bytes())
        .chain([8, color, 0, 0, 1])
        .collect();
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    png
}

fn crc(bytes: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}
