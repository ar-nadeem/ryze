//! Signing in: the camera sends a challenge that only somebody who knows its
//! ENR (the per-device secret from the user's account) can answer.

use super::hl;
use serde_json::Value;

pub const K_AUTH: u16 = 10000;
pub const K_CHALLENGE: u16 = 10001;
pub const K_CHALLENGE_RESPONSE: u16 = 10002;
pub const K_AUTH_RESULT: u16 = 10003;

/// The base station that a battery camera sits behind.
///
/// The two share a UID and the encrypted link belongs to the base, so the
/// transport must be dialled with the base's `enr` and `mac`. The camera is
/// then selected (and woken) by its own MAC during sign-in.
#[derive(Clone)]
pub struct BaseStation {
    pub enr: String,
    pub mac: String,
}

/// 137 = G.711 mu-law, 138 = G.711 A-law, 140 = PCM.
const AUDIO_ENCODERS: &str = r#""audioEncoderList":[137,138,140]"#;

pub fn auth_request(mac: &str, base: Option<&BaseStation>) -> Vec<u8> {
    let json = match base {
        None => format!(r#"{{"cameraInfo":{{{AUDIO_ENCODERS}}}}}"#),
        Some(_) => format!(
            r#"{{"cameraInfo":{{"mac":"{}","encFlag":0,"wakeupFlag":1,{AUDIO_ENCODERS}}}}}"#,
            mac.to_uppercase()
        ),
    };
    hl::build(K_AUTH, json.as_bytes())
}

/// Status byte and challenge of a K10001 frame.
pub fn parse_challenge(frame: &[u8]) -> Option<(u8, [u8; 16])> {
    if frame.len() < 33 || !hl::is_reply(frame, K_CHALLENGE) {
        return None;
    }
    let challenge = frame[17..33].try_into().ok()?;
    Some((frame[16], challenge))
}

pub fn challenge_response(
    challenge: &[u8; 16],
    status: u8,
    enr: &str,
    base: Option<&BaseStation>,
    session: [u8; 4],
) -> Vec<u8> {
    let mut key = enr.as_bytes().to_vec();
    if let Some(base) = base {
        // Status 6 decrypts twice: with the camera's ENR, then the base's.
        key.extend_from_slice(base.enr.as_bytes());
    }
    let mut payload = answer(challenge, status, &key).to_vec();
    payload.extend_from_slice(&session);
    payload.extend_from_slice(&[1, 1]); // video on, audio on
    hl::build(K_CHALLENGE_RESPONSE, &payload)
}

const DEFAULT_KEY: [u8; 16] = [b'F'; 16];

fn answer(challenge: &[u8; 16], status: u8, enr: &[u8]) -> [u8; 16] {
    /// Up to 16 bytes, padded with zeros.
    fn key(part: &[u8]) -> [u8; 16] {
        let mut k = [0; 16];
        let n = part.len().min(16);
        k[..n].copy_from_slice(&part[..n]);
        k
    }
    match status {
        3 => xxtea_decrypt(challenge, &key(enr)),
        6 => {
            let first = if enr.len() >= 16 {
                xxtea_decrypt(challenge, &key(enr))
            } else {
                *challenge
            };
            let second = if enr.len() > 16 {
                key(&enr[16..])
            } else {
                DEFAULT_KEY
            };
            xxtea_decrypt(&first, &second)
        }
        _ => xxtea_decrypt(challenge, &DEFAULT_KEY),
    }
}

/// XXTEA for the one block size used here (four words).
fn xxtea_decrypt(data: &[u8; 16], key: &[u8; 16]) -> [u8; 16] {
    const DELTA: u32 = 0x9E37_79B9;
    const N: usize = 4;
    const ROUNDS: u32 = 6 + 52 / N as u32;

    let words = |b: &[u8; 16]| -> [u32; 4] {
        std::array::from_fn(|i| u32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]))
    };
    let k = words(key);
    let mut v = words(data);

    let mut sum = ROUNDS.wrapping_mul(DELTA);
    let mut y = v[0];
    for _ in 0..ROUNDS {
        let e = (sum >> 2 & 3) as usize;
        for p in (0..N).rev() {
            let z = v[(p + N - 1) % N];
            let mix = ((z >> 5 ^ y << 2).wrapping_add(y >> 3 ^ z << 4))
                ^ ((sum ^ y).wrapping_add(k[(p & 3) ^ e] ^ z));
            v[p] = v[p].wrapping_sub(mix);
            y = v[p];
        }
        sum = sum.wrapping_sub(DELTA);
    }

    let mut out = [0; 16];
    for (bytes, word) in out.as_chunks_mut().0.iter_mut().zip(v) {
        *bytes = word.to_le_bytes();
    }
    out
}

/// The JSON object in a K10003 frame, if it is readable. A reply without one
/// is not a failure: some firmware sends none.
pub fn parse_auth_result(frame: &[u8]) -> Option<Value> {
    if frame.len() <= 16 || !hl::is_reply(frame, K_AUTH_RESULT) || frame[6..8] == [0, 0] {
        return None;
    }
    let start = frame.iter().skip(16).position(|&b| b == b'{')? + 16;
    let value: Value = serde_json::from_slice(&frame[start..]).ok()?;
    let ok = |key: &str, valid: fn(&Value) -> bool| match value.get(key) {
        None | Some(Value::Null) => true,
        Some(v) => valid(v),
    };
    (ok("connectionRes", Value::is_string) && ok("cameraInfo", Value::is_object)).then_some(value)
}

/// Whether the camera says it will send sound. True when it doesn't say.
pub fn advertises_audio(result: Option<&Value>) -> bool {
    let info = result.and_then(|r| r.get("cameraInfo"));
    // WYZEC1 firmware 3.9.4.35 spells the key the second way.
    ["channelRequestResult", "channelResquestResult"]
        .iter()
        .find_map(|k| info?.get(k)?.as_object())
        .and_then(|r| r.get("audio")?.as_str())
        .is_none_or(|audio| audio == "1")
}
