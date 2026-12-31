//! Takes an answer of `next_live` apart. The video itself stays on the
//! JavaScript side; only the few numbers in front of each piece come here.

use js_sys::{ArrayBuffer, Uint8Array};

/// Length, kind, start and capture time.
const FRONT: u32 = 21;
/// What the length counts besides the data.
const COUNTED: u32 = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Header,
    Keyframe,
    Picture,
    Sound,
    End,
}

/// What stands in front of a piece.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Front {
    kind: Option<Kind>,
    size: u32,
    /// Seconds in the stream.
    start: f64,
    /// Unix milliseconds.
    capture: f64,
}

impl Front {
    fn read(bytes: &[u8; FRONT as usize]) -> Option<Self> {
        let (length, rest) = bytes.split_first_chunk::<4>()?;
        let (kind, rest) = rest.split_first()?;
        let (start, rest) = rest.split_first_chunk::<8>()?;
        let capture = rest.first_chunk::<8>()?;
        Some(Self {
            kind: match kind {
                0 => Some(Kind::Header),
                1 => Some(Kind::Keyframe),
                2 => Some(Kind::Picture),
                3 => Some(Kind::Sound),
                4 => Some(Kind::End),
                _ => None,
            },
            size: u32::from_le_bytes(*length).checked_sub(COUNTED)?,
            start: u64::from_le_bytes(*start) as f64 / 1e6,
            capture: i64::from_le_bytes(*capture) as f64 / 1e3,
        })
    }
}

/// Things to do, in order. Neighbouring media is joined, so that it takes one
/// append instead of one per frame.
pub enum Step {
    Header { mime: String, data: Uint8Array },
    Media(Uint8Array),
    End,
}

#[derive(Default)]
pub struct Batch {
    pub steps: Vec<Step>,
    /// Stream position and capture time of each picture.
    pub marks: Vec<(f64, f64)>,
}

/// `None` when the bytes make no sense.
pub fn split(body: &ArrayBuffer) -> Option<Batch> {
    let total = body.byte_length();
    let bytes = Uint8Array::new(body);
    let mut batch = Batch::default();
    let mut media: Vec<Uint8Array> = Vec::new();
    let mut at = 0;
    while at < total {
        if total - at < FRONT {
            return None;
        }
        let mut front = [0; FRONT as usize];
        bytes.subarray(at, at + FRONT).copy_to(&mut front);
        let front = Front::read(&front)?;
        let from = at + FRONT;
        let to = from.checked_add(front.size).filter(|to| *to <= total)?;
        at = to;
        let data = bytes.subarray(from, to);
        match front.kind {
            Some(Kind::Header) => {
                batch.steps.extend(join(&mut media));
                batch.steps.push(header(&data)?);
            }
            Some(Kind::End) => {
                batch.steps.extend(join(&mut media));
                batch.steps.push(Step::End);
            }
            Some(kind) => {
                if kind != Kind::Sound {
                    batch.marks.push((front.start, front.capture));
                }
                media.push(data);
            }
            // Something newer than this page knows.
            None => {}
        }
    }
    batch.steps.extend(join(&mut media));
    Some(batch)
}

/// Width and height (not needed: the video knows), the MIME type, the start.
fn header(data: &Uint8Array) -> Option<Step> {
    let size = data.length();
    if size < 10 {
        return None;
    }
    let mut length = [0; 2];
    data.subarray(8, 10).copy_to(&mut length);
    let end = 10 + u32::from(u16::from_le_bytes(length));
    if end > size {
        return None;
    }
    let mime = String::from_utf8(data.subarray(10, end).to_vec()).ok()?;
    Some(Step::Header { mime, data: data.subarray(end, size) })
}

fn join(pieces: &mut Vec<Uint8Array>) -> Option<Step> {
    let joined = match pieces.len() {
        0 => return None,
        1 => pieces[0].clone(),
        _ => {
            let all = Uint8Array::new_with_length(pieces.iter().map(Uint8Array::length).sum());
            let mut at = 0;
            for piece in &*pieces {
                all.set(piece, at);
                at += piece.length();
            }
            all
        }
    };
    pieces.clear();
    Some(Step::Media(joined))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(length: u32, kind: u8) -> [u8; 21] {
        let mut out = [0; 21];
        out[..4].copy_from_slice(&length.to_le_bytes());
        out[4] = kind;
        out[5..13].copy_from_slice(&1_500_000_u64.to_le_bytes());
        out[13..].copy_from_slice(&1_700_000_000_123_000_i64.to_le_bytes());
        out
    }

    #[test]
    fn length_counts_everything_after_itself() {
        let read = Front::read(&front(117, 1)).unwrap();
        assert_eq!((read.kind, read.size), (Some(Kind::Keyframe), 100));
        assert_eq!((read.start, read.capture), (1.5, 1_700_000_000_123.0));
        assert_eq!(Front::read(&front(17, 4)).unwrap().size, 0);
    }

    #[test]
    fn nonsense_is_refused() {
        assert_eq!(Front::read(&front(16, 1)), None);
        assert_eq!(Front::read(&front(17, 9)).unwrap().kind, None);
    }
}
