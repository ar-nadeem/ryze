//! The "HL" command frame that every Wyze command and reply uses.
//!
//! ```text
//! 0-1  "HL"      4-5  command id (LE)      8-15 reserved
//! 2    version   6-7  payload length (LE)  16+  payload
//! ```

const HEADER: usize = 16;

pub fn build(cmd: u16, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; HEADER];
    b[..3].copy_from_slice(b"HL\x05");
    b[4..6].copy_from_slice(&cmd.to_le_bytes());
    // Only 16 bits on the wire. Every payload here is far shorter.
    b[6..8].copy_from_slice(&(payload.len() as u16).to_le_bytes());
    b.extend_from_slice(payload);
    b
}

/// Command id and payload. A payload cut short is returned as far as it goes.
pub fn parse(data: &[u8]) -> Option<(u16, &[u8])> {
    if data.len() < HEADER || !data.starts_with(b"HL") {
        return None;
    }
    let cmd = u16::from_le_bytes([data[4], data[5]]);
    let len = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let rest = &data[HEADER..];
    Some((cmd, &rest[..len.min(rest.len())]))
}

fn find(data: &[u8], offset: usize) -> Option<&[u8]> {
    let last = data.len().checked_sub(HEADER)?;
    (offset..=last)
        .find(|&i| data[i..].starts_with(b"HL"))
        .map(|i| &data[i..])
}

/// Finds the HL frame in a reply. Replies over plain TUTK start with it; over
/// DTLS it follows a 32 or 36 byte envelope.
pub fn extract(data: &[u8]) -> Option<&[u8]> {
    if data.starts_with(b"HL") {
        return Some(data);
    }
    // The second envelope (36 bytes) is covered by the same search.
    find(data, 32)
}

pub fn is_reply(data: &[u8], cmd: u16) -> bool {
    extract(data).and_then(parse).is_some_and(|(c, _)| c == cmd)
}

/// Payload of a reply that carries one HL frame, or nothing.
pub fn payload(data: &[u8]) -> Option<&[u8]> {
    extract(data).and_then(parse).map(|(_, p)| p)
}
