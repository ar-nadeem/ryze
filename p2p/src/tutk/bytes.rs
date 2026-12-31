//! Bounds-safe little-endian access. Reads past the end give zero and writes
//! past the end are cut, so a short packet can never panic.

pub(crate) fn le16(b: &[u8], off: usize) -> u16 {
    b.get(off..)
        .and_then(|b| b.first_chunk())
        .map_or(0, |b| u16::from_le_bytes(*b))
}

pub(crate) fn le32(b: &[u8], off: usize) -> u32 {
    b.get(off..)
        .and_then(|b| b.first_chunk())
        .map_or(0, |b| u32::from_le_bytes(*b))
}

/// Like Go's `copy(b[off:], src)`: copies what fits.
pub(crate) fn put(b: &mut [u8], off: usize, src: &[u8]) {
    if let Some(dst) = b.get_mut(off..) {
        let n = dst.len().min(src.len());
        dst[..n].copy_from_slice(&src[..n]);
    }
}

pub(crate) fn put16(b: &mut [u8], off: usize, v: u16) {
    put(b, off, &v.to_le_bytes());
}

pub(crate) fn put32(b: &mut [u8], off: usize, v: u32) {
    put(b, off, &v.to_le_bytes());
}

/// True when sequence number `a` is later than `b`, across the 16-bit wrap.
pub(crate) fn newer16(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) > 0
}
