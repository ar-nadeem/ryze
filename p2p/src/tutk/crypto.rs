//! TUTK's "TransCode" packet scrambling and the XXTEA variants Wyze uses for
//! its challenge. Neither gives security; they only have to match the camera.

use super::bytes::{le32, put32};

// I'd like to say hello to Charlie. Your name is forever etched into the
// history of streaming software.
const CHARLIE: &[u8; 32] = b"Charlie is the designer of P2P!!";

fn swap(src: &[u8]) -> Vec<u8> {
    let order: &[usize] = match src.len() {
        2 => &[1, 0],
        4 => &[2, 3, 0, 1],
        8 => &[7, 4, 3, 2, 1, 6, 5, 0],
        16 => &[11, 9, 8, 15, 13, 10, 12, 14, 2, 1, 5, 0, 6, 4, 7, 3],
        _ => return src.to_vec(),
    };
    order.iter().map(|&i| src[i]).collect()
}

fn xor(b: &mut [u8]) {
    for (b, k) in b.iter_mut().zip(CHARLIE) {
        *b ^= k;
    }
}

/// Rotates the four words of a block left by `0, 4, 8, 12` plus `extra`, or
/// right by the same amounts.
fn rotate(b: &mut [u8], extra: u32, left: bool) {
    for i in 0..4 {
        let x = le32(b, i * 4);
        let n = i as u32 * 4 + extra;
        let x = if left {
            x.rotate_left(n)
        } else {
            x.rotate_right(n)
        };
        put32(b, i * 4, x);
    }
}

pub fn reverse_transcode_partial(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let (blocks, tail) = src.as_chunks::<16>();
    for block in blocks {
        let mut b = block.to_vec();
        rotate(&mut b, 3, true);
        let mut b = swap(&b);
        xor(&mut b);
        rotate(&mut b, 1, true);
        out.extend(b);
    }
    let mut tail = swap(tail);
    xor(&mut tail);
    out.extend(tail);
    out
}

pub fn transcode_partial(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let (blocks, tail) = src.as_chunks::<16>();
    for block in blocks {
        let mut b = block.to_vec();
        rotate(&mut b, 1, false);
        xor(&mut b);
        let mut b = swap(&b);
        rotate(&mut b, 3, false);
        out.extend(b);
    }
    let mut tail = tail.to_vec();
    xor(&mut tail);
    out.extend(swap(&tail));
    out
}

fn blob(src: &[u8], f: fn(&[u8]) -> Vec<u8>, plain_flag: impl Fn(&[u8]) -> u8) -> Vec<u8> {
    let Some((header, body)) = src.split_at_checked(16) else {
        return f(src);
    };
    let mut out = f(header);
    if plain_flag(&out) & 1 != 0 {
        // Partial: only the first 48 bytes after the header are scrambled.
        let (scrambled, clear) = body.split_at(body.len().min(48));
        out.extend(f(scrambled));
        out.extend_from_slice(clear);
    } else {
        out.extend(f(body));
    }
    out
}

/// Scrambles a packet. Bit 0 of its byte 3 selects partial scrambling.
pub fn transcode_blob(src: &[u8]) -> Vec<u8> {
    blob(src, transcode_partial, |_| src[3])
}

pub fn reverse_transcode_blob(src: &[u8]) -> Vec<u8> {
    blob(src, reverse_transcode_partial, |header| header[3])
}

const DELTA: u32 = 0x9e37_79b9;

fn words(b: &[u8]) -> Vec<u32> {
    let (words, _) = b.as_chunks();
    words.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

/// TUTK's own 16-byte XXTEA. Its mixing differs from the standard only in
/// which half of the result the shifts are added to.
pub fn xxtea_decrypt(src: &[u8; 16], key: &[u8; 16]) -> [u8; 16] {
    let mut w = words(src);
    let k = words(key);
    let rounds = 52 / 4 + 6;
    let mut sum = DELTA.wrapping_mul(rounds);
    for _ in 0..rounds {
        let mut w0 = w[0];
        let i2 = ((sum >> 2) & 3) as usize;
        for i in (0..4).rev() {
            let wi = w[(i + 3) & 3];
            let t1 = (w0 ^ sum).wrapping_add(wi ^ k[i ^ i2]);
            let t2 = (wi >> 5) ^ (w0 << 2);
            let t3 = (w0 >> 3) ^ (wi << 4);
            w[i] = w[i].wrapping_sub(t1 ^ t2.wrapping_add(t3));
            w0 = w[i];
        }
        sum = sum.wrapping_sub(DELTA);
    }
    let mut out = [0; 16];
    for (i, w) in w.iter().enumerate() {
        put32(&mut out, i * 4, *w);
    }
    out
}

/// XXTEA for any length, or `None` for less than 8 bytes of data or 16 of key.
/// Bytes after the last full word come out as zero.
pub fn xxtea_decrypt_var(data: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 8 || key.len() < 16 {
        return None;
    }
    let k = words(&key[..16]);
    let mut v = words(data);
    let n = v.len();
    let rounds = 6 + 52 / n as u32;
    let mut sum = DELTA.wrapping_mul(rounds);
    let mut y = v[0];
    for _ in 0..rounds {
        let e = ((sum >> 2) & 3) as usize;
        for p in (0..n).rev() {
            let z = v[if p == 0 { n - 1 } else { p - 1 }];
            let mx = ((z >> 5) ^ (y << 2)).wrapping_add((y >> 3) ^ (z << 4))
                ^ ((sum ^ y).wrapping_add(k[(p & 3) ^ e] ^ z));
            v[p] = v[p].wrapping_sub(mx);
            y = v[p];
        }
        sum = sum.wrapping_sub(DELTA);
    }
    let mut out = vec![0; data.len()];
    for (i, w) in v.iter().enumerate() {
        put32(&mut out, i * 4, *w);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::testing::{Vectors, hex};
    use super::*;

    #[test]
    fn xxtea_known_answer() {
        assert_eq!(
            &xxtea_decrypt(b"WERhJxb87WF3zgPa", b"GAgDiwVPg2E4GMke"),
            b"\xc4\xa6\x2c\xa1\x10\x64\x17\xa5\xda\x02\xe1\x62\xa5\xf0\x62\x71"
        );
    }

    #[test]
    fn transcode_partial_round_trip() {
        for n in [1, 2, 3, 4, 7, 8, 15, 16, 17, 31, 32, 48, 100] {
            let src: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
            assert_eq!(reverse_transcode_partial(&transcode_partial(&src)), src);
            assert_eq!(transcode_partial(&reverse_transcode_partial(&src)), src);
        }
    }

    #[test]
    fn transcode_blob_round_trip() {
        for n in [1usize, 16, 17, 48, 64, 65, 200] {
            for parity in [0, 1] {
                let mut src: Vec<u8> = (0..n).map(|i| (i * 13 + 5) as u8).collect();
                if n > 3 {
                    src[3] = (src[3] & !1) | parity;
                }
                let enc = transcode_blob(&src);
                assert_eq!(reverse_transcode_blob(&enc), src);
                assert!(n < 16 || enc != src);
            }
        }
    }

    #[test]
    fn matches_go() {
        let v = Vectors::load("tutk_crypto.txt");
        for r in v.rows("partial", 3) {
            let src = hex(&r[0]);
            assert_eq!(transcode_partial(&src), hex(&r[1]));
            assert_eq!(reverse_transcode_partial(&src), hex(&r[2]));
        }
        for r in v.rows("blob", 2) {
            assert_eq!(transcode_blob(&hex(&r[0])), hex(&r[1]));
            assert_eq!(reverse_transcode_blob(&hex(&r[1])), hex(&r[0]));
        }
        let block = |s: &str| hex(s).try_into().unwrap();
        for r in v.rows("xxtea", 3) {
            let out = xxtea_decrypt(&block(&r[0]), &block(&r[1]));
            assert_eq!(out[..], hex(&r[2]));
        }
        for r in v.rows("xxteavar", 3) {
            let out = xxtea_decrypt_var(&hex(&r[0]), &hex(&r[1]));
            assert_eq!(out, Some(hex(&r[2])));
        }
    }
}
