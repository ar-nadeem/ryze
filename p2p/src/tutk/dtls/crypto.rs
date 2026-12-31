//! TLS 1.2 key derivation, key agreement and record protection for the two
//! suites Wyze cameras use.

use hmac::{Hmac, KeyInit, Mac};
use p256::elliptic_curve::sec1::ToSec1Point;
use sha2::{Digest, Sha256};
use subtle::{Choice, ConditionallySelectable, ConstantTimeEq, ConstantTimeGreater};

/// TLS_ECDHE_PSK_WITH_CHACHA20_POLY1305_SHA256
pub(crate) const SUITE_CHACHA: u16 = 0xCCAC;
/// TLS_PSK_WITH_AES_128_CBC_SHA256
pub(crate) const SUITE_CBC: u16 = 0x00AE;

pub(super) fn random<const N: usize>() -> Result<[u8; N], getrandom::Error> {
    let mut b = [0; N];
    getrandom::fill(&mut b)?;
    Ok(b)
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    parts.iter().for_each(|p| mac.update(p));
    mac.finalize().into_bytes().into()
}

/// The TLS 1.2 PRF. The seed is the parts one after the other.
fn prf(secret: &[u8], seed: &[&[u8]], len: usize) -> Vec<u8> {
    let seed = seed.concat();
    let mut a = hmac_sha256(secret, &[&seed]);
    let mut out = Vec::with_capacity(len + 32);
    while out.len() < len {
        out.extend(hmac_sha256(secret, &[&a, &seed]));
        a = hmac_sha256(secret, &[&a]);
    }
    out.truncate(len);
    out
}

/// Premaster secret of a PSK suite: `ecdhe` is the exchange's result, or as many
/// zeros as the key is long without one (RFC 4279, RFC 5489).
pub(super) fn premaster(psk: &[u8], ecdhe: Option<&[u8]>) -> Vec<u8> {
    let zeros = vec![0; psk.len()];
    let other = ecdhe.unwrap_or(&zeros);
    [
        &(other.len() as u16).to_be_bytes(),
        other,
        &(psk.len() as u16).to_be_bytes(),
        psk,
    ]
    .concat()
}

pub(super) fn master_secret(premaster: &[u8], client: &[u8; 32], server: &[u8; 32]) -> Vec<u8> {
    prf(premaster, &[b"master secret", client, server], 48)
}

/// The content of a Finished message.
pub(super) fn verify_data(master: &[u8], transcript: &[u8], client: bool) -> Vec<u8> {
    let label: &[u8] = match client {
        true => b"client finished",
        false => b"server finished",
    };
    prf(master, &[label, &Sha256::digest(transcript)], 12)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    X25519,
    P256,
    P384,
}

impl Group {
    pub fn from_id(id: u16) -> Option<Group> {
        [Group::X25519, Group::P256, Group::P384]
            .into_iter()
            .find(|g| g.id() == id)
    }

    pub fn id(self) -> u16 {
        match self {
            Group::P256 => 0x0017,
            Group::P384 => 0x0018,
            Group::X25519 => 0x001d,
        }
    }
}

/// Our half of an ECDHE exchange.
pub(super) enum EcdheKey {
    X25519(x25519_dalek::StaticSecret),
    P256(p256::SecretKey),
    P384(p384::SecretKey),
}

impl EcdheKey {
    pub fn generate(group: Group) -> Result<EcdheKey, getrandom::Error> {
        loop {
            // Fails only for a number outside the group, once in 2^32 or less.
            if let Some(key) = EcdheKey::from_bytes(group, &random::<48>()?) {
                return Ok(key);
            }
        }
    }

    pub fn from_bytes(group: Group, b: &[u8; 48]) -> Option<EcdheKey> {
        let short: [u8; 32] = *b.first_chunk()?;
        match group {
            Group::X25519 => Some(EcdheKey::X25519(short.into())),
            Group::P256 => p256::SecretKey::from_slice(&short).ok().map(EcdheKey::P256),
            Group::P384 => p384::SecretKey::from_slice(b).ok().map(EcdheKey::P384),
        }
    }

    pub fn public(&self) -> Vec<u8> {
        match self {
            EcdheKey::X25519(k) => x25519_dalek::PublicKey::from(k).as_bytes().to_vec(),
            EcdheKey::P256(k) => k.public_key().to_sec1_point(false).as_bytes().to_vec(),
            EcdheKey::P384(k) => k.public_key().to_sec1_point(false).as_bytes().to_vec(),
        }
    }

    /// The shared secret, or `None` when the peer's key is not valid.
    pub fn agree(&self, peer: &[u8]) -> Option<Vec<u8>> {
        // Like the reference, take only uncompressed points on the P curves.
        let uncompressed = peer.first() == Some(&4);
        match self {
            EcdheKey::X25519(k) => {
                let peer: [u8; 32] = peer.try_into().ok()?;
                let shared = k.diffie_hellman(&peer.into());
                shared
                    .was_contributory()
                    .then(|| shared.as_bytes().to_vec())
            }
            EcdheKey::P256(k) if uncompressed => {
                let peer = p256::PublicKey::from_sec1_bytes(peer).ok()?;
                let shared = p256::ecdh::diffie_hellman(k.to_nonzero_scalar(), peer.as_affine());
                Some(shared.raw_secret_bytes().to_vec())
            }
            EcdheKey::P384(k) if uncompressed => {
                let peer = p384::PublicKey::from_sec1_bytes(peer).ok()?;
                let shared = p384::ecdh::diffie_hellman(k.to_nonzero_scalar(), peer.as_affine());
                Some(shared.raw_secret_bytes().to_vec())
            }
            _ => None,
        }
    }
}

/// What a record's protection covers besides its content.
#[derive(Clone, Copy)]
pub(super) struct RecordId {
    pub kind: u8,
    pub version: [u8; 2],
    pub epoch: u16,
    pub seq: u64, // 48 bits
}

impl RecordId {
    /// Epoch and sequence number as they appear in the header.
    pub fn number(&self) -> [u8; 8] {
        ((u64::from(self.epoch) << 48) | self.seq).to_be_bytes()
    }

    fn associated_data(&self, len: usize) -> [u8; 13] {
        let mut aad = [0; 13];
        aad[..8].copy_from_slice(&self.number());
        aad[8] = self.kind;
        aad[9..11].copy_from_slice(&self.version);
        aad[11..].copy_from_slice(&(len as u16).to_be_bytes());
        aad
    }
}

/// Keys for one direction.
pub(super) enum RecordKeys {
    ChaCha {
        key: Box<chacha20poly1305::ChaCha20Poly1305>,
        iv: [u8; 12],
    },
    Cbc {
        key: [u8; 16],
        mac: [u8; 32],
    },
}

/// Derives the client's and the server's record keys.
pub(super) fn record_keys(
    suite: u16,
    master: &[u8],
    client: &[u8; 32],
    server: &[u8; 32],
) -> (RecordKeys, RecordKeys) {
    let seed: [&[u8]; 3] = [b"key expansion", server, client];
    if suite == SUITE_CHACHA {
        let k = prf(master, &seed, 2 * 32 + 2 * 12);
        let keys = |key: usize, iv: usize| RecordKeys::ChaCha {
            key: Box::new(
                chacha20poly1305::ChaCha20Poly1305::new_from_slice(&k[key..key + 32])
                    .expect("the key has 32 bytes"),
            ),
            iv: std::array::from_fn(|i| k[iv + i]),
        };
        (keys(0, 64), keys(32, 76))
    } else {
        let k = prf(master, &seed, 2 * 32 + 2 * 16);
        let keys = |mac: usize, key: usize| RecordKeys::Cbc {
            key: std::array::from_fn(|i| k[key + i]),
            mac: std::array::from_fn(|i| k[mac + i]),
        };
        (keys(0, 64), keys(32, 80))
    }
}

impl RecordKeys {
    /// Protects a record's content. `explicit_iv` is used by CBC only and must
    /// be random.
    pub fn seal(&self, id: RecordId, plain: &[u8], explicit_iv: [u8; 16]) -> Vec<u8> {
        match self {
            RecordKeys::ChaCha { key, iv } => {
                use chacha20poly1305::aead::{Aead, Payload};
                let payload = Payload {
                    msg: plain,
                    aad: &id.associated_data(plain.len()),
                };
                key.encrypt(&nonce(iv, id).into(), payload)
                    .expect("a record is far below the cipher's limit")
            }
            RecordKeys::Cbc { key, mac } => {
                use cbc::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::NoPadding};
                let tag = hmac_sha256(mac, &[&id.associated_data(plain.len()), plain]);
                let mut b = [&explicit_iv, plain, &tag].concat();
                let pad = 16 - b.len() % 16;
                b.resize(b.len() + pad, pad as u8 - 1);
                let n = b.len() - 16;
                cbc::Encryptor::<aes::Aes128>::new(key.into(), &explicit_iv.into())
                    .encrypt_padded::<NoPadding>(&mut b[16..], n)
                    .expect("the content fills whole blocks");
                b
            }
        }
    }

    /// Checks and opens a record's content.
    pub fn open(&self, id: RecordId, body: &[u8]) -> Option<Vec<u8>> {
        match self {
            RecordKeys::ChaCha { key, iv } => {
                use chacha20poly1305::aead::{Aead, Payload};
                let len = body.len().checked_sub(16).filter(|&n| n > 0)?;
                let payload = Payload {
                    msg: body,
                    aad: &id.associated_data(len),
                };
                key.decrypt(&nonce(iv, id).into(), payload).ok()
            }
            RecordKeys::Cbc { key, mac } => open_cbc(key, mac, id, body),
        }
    }
}

fn nonce(iv: &[u8; 12], id: RecordId) -> [u8; 12] {
    let mut nonce = *iv;
    for (n, b) in nonce[4..].iter_mut().zip(id.number()) {
        *n ^= b;
    }
    nonce
}

/// Checks padding and MAC together, so that a failure does not tell which of
/// them was wrong.
fn open_cbc(key: &[u8; 16], mac: &[u8; 32], id: RecordId, body: &[u8]) -> Option<Vec<u8>> {
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::NoPadding};
    const MAC: usize = 32;
    let (iv, body) = body.split_first_chunk::<16>()?;
    if body.len() % 16 != 0 || body.len() < MAC + 1 {
        return None;
    }
    let mut b = body.to_vec();
    cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded::<NoPadding>(&mut b)
        .ok()?;

    let pad = u32::from(b[b.len() - 1]);
    let mut good = !pad.ct_gt(&((b.len() - MAC - 1) as u32));
    for (i, &byte) in b.iter().rev().take(256).enumerate() {
        let outside: Choice = (i as u32).ct_gt(&pad);
        good &= outside | u32::from(byte).ct_eq(&pad);
    }
    let remove = u32::conditional_select(&1, &(pad + 1), good) as usize;
    let end = b.len() - MAC - remove;
    let want = hmac_sha256(mac, &[&id.associated_data(end), &b[..end]]);
    good &= want.ct_eq(&b[end..end + MAC]);
    b.truncate(end);
    bool::from(good).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Vectors, hex};
    use super::*;

    fn id(v: &[String]) -> RecordId {
        RecordId {
            kind: v[0].parse().unwrap(),
            version: [0xfe, 0xfd],
            epoch: v[1].parse().unwrap(),
            seq: v[2].parse().unwrap(),
        }
    }

    #[test]
    fn matches_go() {
        let v = Vectors::load("dtls_crypto.txt");
        for r in v.rows("schedule", 5) {
            let [pre, client, server] = [0, 1, 2].map(|i| hex(&r[i]));
            let (client, server) = (client.try_into().unwrap(), server.try_into().unwrap());
            assert_eq!(master_secret(&pre, &client, &server), hex(&r[3]));
            assert_eq!(verify_data(&hex(&r[3]), b"transcript", true), hex(&r[4]));
        }
        for r in v.rows("premaster", 3) {
            let ecdhe = Some(hex(&r[1])).filter(|b| !b.is_empty());
            assert_eq!(premaster(&hex(&r[0]), ecdhe.as_deref()), hex(&r[2]));
        }
        for r in v.rows("ecdh", 5) {
            let group = Group::from_id(r[0].parse().unwrap()).unwrap();
            let mut secret = [0; 48];
            let bytes = hex(&r[1]);
            secret[..bytes.len()].copy_from_slice(&bytes);
            let key = EcdheKey::from_bytes(group, &secret).unwrap();
            assert_eq!(key.public(), hex(&r[2]));
            assert_eq!(key.agree(&hex(&r[3])), Some(hex(&r[4])));
        }
        // suite, master, client random, server random, by client, record, plain, sealed
        for r in v.rows("record", 10) {
            let suite = r[0].parse().unwrap();
            let [master, client, server] = [1, 2, 3].map(|i| hex(&r[i]));
            let keys = record_keys(
                suite,
                &master,
                &client.try_into().unwrap(),
                &server.try_into().unwrap(),
            );
            let keys = if r[4] == "1" { keys.0 } else { keys.1 };
            let (id, plain, sealed) = (id(&r[5..8]), hex(&r[8]), hex(&r[9]));
            let iv = *sealed.first_chunk().unwrap();
            assert_eq!(keys.seal(id, &plain, iv), sealed);
            assert_eq!(keys.open(id, &sealed), Some(plain));
            for i in 0..sealed.len() {
                let mut bad = sealed.clone();
                bad[i] ^= 1;
                assert_eq!(keys.open(id, &bad), None);
                assert_eq!(keys.open(id, &sealed[..i]), None);
            }
        }
    }

    #[test]
    fn invalid_peer_keys() {
        let key = |g| EcdheKey::generate(g).unwrap();
        assert_eq!(key(Group::X25519).agree(&[0; 32]), None); // low order
        assert_eq!(key(Group::X25519).agree(&[9; 31]), None);
        for (group, len) in [(Group::P256, 65), (Group::P384, 97)] {
            assert_eq!(key(group).agree(&[4; 97][..len]), None); // not on the curve
            assert_eq!(key(group).agree(&[]), None);
            assert_eq!(key(group).agree(&[0]), None); // point at infinity
            let shared = key(group).agree(&key(group).public()).unwrap();
            assert_eq!(shared.len(), len / 2);
        }
    }

    // Every padding length must be taken, and a wrong byte in it refused.
    #[test]
    fn cbc_padding() {
        let (key, mac) = ([7; 16], [9; 32]);
        let keys = RecordKeys::Cbc { key, mac };
        let id = RecordId {
            kind: 23,
            version: [0xfe, 0xfd],
            epoch: 1,
            seq: 5,
        };
        for n in 0..40 {
            let plain = vec![n as u8; n];
            let sealed = keys.seal(id, &plain, [3; 16]);
            assert_eq!(keys.open(id, &sealed), Some(plain));
            let other = RecordId { seq: 6, ..id };
            assert_eq!(keys.open(other, &sealed), None);
        }
    }
}
