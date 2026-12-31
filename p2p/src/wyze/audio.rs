//! Codec numbers, AAC headers, G.711 and FLAC.

/// Codec numbers in the camera's frame headers.
pub mod id {
    pub const H264: u8 = 0x4E;
    pub const MJPEG: u8 = 0x4F;
    pub const H265: u8 = 0x50;

    pub const AAC_RAW: u8 = 0x86;
    pub const AAC_ADTS: u8 = 0x87;
    pub const AAC_LATM: u8 = 0x88;
    pub const PCM_MULAW: u8 = 0x89;
    pub const PCM_ALAW: u8 = 0x8A;
    pub const ADPCM: u8 = 0x8B;
    pub const PCM_S16LE: u8 = 0x8C;
    pub const SPEEX: u8 = 0x8D;
    pub const MP3: u8 = 0x8E;
    pub const G726: u8 = 0x8F;
    pub const AAC_WYZE: u8 = 0x90;
    pub const OPUS: u8 = 0x92;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    H265,
    Mjpeg,
    Aac,
    PcmMulaw,
    PcmAlaw,
    PcmS16le,
    Mp3,
    Opus,
}

impl Codec {
    /// `None` for codecs nothing here can use, such as the G.726 sound of the
    /// first Wyze Cam Outdoor.
    pub fn from_id(id: u8) -> Option<Self> {
        Some(match id {
            id::H264 => Self::H264,
            id::H265 => Self::H265,
            id::MJPEG => Self::Mjpeg,
            id::AAC_RAW | id::AAC_ADTS | id::AAC_LATM | id::AAC_WYZE => Self::Aac,
            id::PCM_MULAW => Self::PcmMulaw,
            id::PCM_ALAW => Self::PcmAlaw,
            id::PCM_S16LE => Self::PcmS16le,
            id::MP3 => Self::Mp3,
            id::OPUS => Self::Opus,
            _ => return None,
        })
    }

    pub fn is_video(self) -> bool {
        matches!(self, Self::H264 | Self::H265 | Self::Mjpeg)
    }

    /// Bytes per sample of the uncompressed codecs.
    pub fn sample_bytes(self) -> Option<usize> {
        match self {
            Self::PcmMulaw | Self::PcmAlaw => Some(1),
            Self::PcmS16le => Some(2),
            _ => None,
        }
    }
}

pub fn is_audio_id(id: u8) -> bool {
    (id::AAC_RAW..=id::OPUS).contains(&id)
}

/// Samples in one frame of the camera's speaker.
pub fn samples_per_frame(codec: u8) -> u32 {
    match codec {
        id::PCM_MULAW | id::PCM_ALAW | id::PCM_S16LE | id::ADPCM | id::SPEEX | id::G726 => 160,
        id::MP3 => 1152,
        id::OPUS => 960,
        _ => 1024,
    }
}

const AAC_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

fn aac_rate_index(rate: u32) -> Option<u8> {
    AAC_RATES.iter().position(|&r| r == rate).map(|i| i as u8)
}

/// Length of the ADTS header in front of an AAC frame; zero without one.
pub fn adts_header_len(b: &[u8]) -> usize {
    if b.len() < 7 || b[0] != 0xFF || b[1] & 0b1111_0110 != 0xF0 {
        0
    } else if b[1] & 1 == 0 {
        9.min(b.len()) // has a checksum
    } else {
        7
    }
}

/// ADTS header for one AAC-LC frame of `len` bytes. `None` for a sample rate
/// or length that ADTS can't express.
pub fn adts_header(rate: u32, channels: u8, len: usize) -> Option<[u8; 7]> {
    let index = aac_rate_index(rate)?;
    let size = u16::try_from(len + 7).ok().filter(|s| *s < 1 << 13)?;
    Some([
        0xFF,
        0xF1,
        1 << 6 | index << 2 | channels >> 2 & 1,
        channels << 6 | (size >> 11) as u8,
        (size >> 3) as u8,
        (size << 5) as u8 | 0x1F,
        0xFC,
    ])
}

/// AudioSpecificConfig for AAC-LC.
pub fn aac_config(rate: u32, channels: u8) -> Vec<u8> {
    let channels = u64::from(channels & 0xF);
    match aac_rate_index(rate) {
        Some(i) => {
            let v = 2 << 11 | u64::from(i) << 7 | channels << 3;
            (v as u16).to_be_bytes().to_vec()
        }
        None => {
            // 5 bits type, 4 bits escape, 24 bits rate, 4 bits channels.
            let v = 2 << 35 | 0xF << 31 | u64::from(rate & 0xFF_FFFF) << 7 | channels << 3;
            v.to_be_bytes()[3..].to_vec()
        }
    }
}

pub fn mulaw_to_pcm(b: u8) -> i16 {
    let b = !b;
    let exponent = b >> 4 & 7;
    let data = ((i32::from(b & 0x0F | 0x10) << 1 | 1) << (exponent + 2)) - 0x84;
    match (b & 0x80 != 0, data) {
        (false, _) => data as i16,
        (true, 0) => -1,
        (true, _) => -data as i16,
    }
}

pub fn alaw_to_pcm(b: u8) -> i16 {
    let b = b ^ 0xD5;
    let exponent = b >> 4 & 7;
    let mut data = (i32::from(b & 0x0F) << 4) + 8;
    if exponent != 0 {
        data |= 0x100;
    }
    if exponent > 1 {
        data <<= exponent - 1;
    }
    if b & 0x80 == 0 { data as i16 } else { -data as i16 }
}

pub fn pcm_to_mulaw(pcm: i16) -> u8 {
    const BIAS: i32 = 0x84;
    let sign = if pcm < 0 { 0x80 } else { 0 };
    let v = i32::from(pcm).abs().min(0x7FFF - BIAS) + BIAS;
    let exponent = 24 - v.leading_zeros(); // v is 0x84..=0x7FFF, so 0..=7
    !(sign | (exponent << 4) as u8 | (v >> (exponent + 3)) as u8 & 0x0F)
}

pub fn pcm_to_alaw(pcm: i16) -> u8 {
    let sign = if pcm < 0 { 0x80 } else { 0 };
    let v = i32::from(pcm).abs().min(0x7FFF);
    let exponent = 24u32.saturating_sub(v.leading_zeros());
    let mantissa = if exponent == 0 { v >> 4 } else { v >> (exponent + 3) };
    (sign | (exponent << 4) as u8 | mantissa as u8 & 0x0F) ^ 0xD5
}

/// Decodes one of the uncompressed codecs to 16-bit samples.
pub fn to_pcm(codec: Codec, data: &[u8]) -> Option<Vec<i16>> {
    Some(match codec {
        Codec::PcmMulaw => data.iter().map(|&b| mulaw_to_pcm(b)).collect(),
        Codec::PcmAlaw => data.iter().map(|&b| alaw_to_pcm(b)).collect(),
        Codec::PcmS16le => data
            .as_chunks()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect(),
        _ => return None,
    })
}

pub fn from_pcm(codec: Codec, samples: &[i16]) -> Option<Vec<u8>> {
    Some(match codec {
        Codec::PcmMulaw => samples.iter().map(|&s| pcm_to_mulaw(s)).collect(),
        Codec::PcmAlaw => samples.iter().map(|&s| pcm_to_alaw(s)).collect(),
        Codec::PcmS16le => samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
        _ => return None,
    })
}

/// Browsers can't play G.711 or raw PCM through Media Source, but they do play
/// FLAC, which can hold the samples unchanged.
pub mod flac {
    /// Largest block announced in the stream header.
    pub const MAX_SAMPLES: usize = 32768;

    /// The STREAMINFO block, with its header, as an MP4 `dfLa` box wants it.
    pub fn stream_info(rate: u32, channels: u8) -> [u8; 38] {
        let mut b = [0; 38];
        b[0] = 0x80; // last metadata block, type 0
        b[3] = 34;
        // QuickTime wants equal minimum and maximum block sizes, 32768 at most.
        b[4..6].copy_from_slice(&(MAX_SAMPLES as u16).to_be_bytes());
        b[6..8].copy_from_slice(&(MAX_SAMPLES as u16).to_be_bytes());
        b[14] = (rate >> 12) as u8;
        b[15] = (rate >> 4) as u8;
        b[16] = (rate << 4) as u8 | (channels.max(1) - 1) << 1;
        b[17] = 0xF0; // 16 bits per sample
        b
    }

    /// One frame of interleaved samples. Each channel is stored verbatim.
    /// `None` for a block that is empty, too long or not whole, or for a
    /// format FLAC frames can't name.
    pub fn frame(samples: &[i16], channels: u8, rate: u32, first_sample: u64) -> Option<Vec<u8>> {
        let step = usize::from(channels);
        if !(1..=2).contains(&channels) || !samples.len().is_multiple_of(step) {
            return None;
        }
        let block = samples.len() / step;
        if !(1..=MAX_SAMPLES).contains(&block) {
            return None;
        }
        let rate_code = match rate {
            8000 => 4,
            16000 => 5,
            22050 => 6,
            24000 => 7,
            32000 => 8,
            44100 => 9,
            48000 => 10,
            96000 => 11,
            1..=65535 => 13, // rate follows, in Hz
            _ => return None,
        };
        let mut b = Vec::with_capacity(samples.len() * 2 + 24);
        // Sync, variable block size; 16-bit block size follows.
        b.extend_from_slice(&[0xFF, 0xF9, 0x70 | rate_code, (channels - 1) << 4 | 0x08]);
        write_number(&mut b, first_sample);
        b.extend_from_slice(&((block - 1) as u16).to_be_bytes());
        if rate_code == 13 {
            b.extend_from_slice(&(rate as u16).to_be_bytes());
        }
        b.push(crc8(&b));
        for channel in 0..step {
            b.push(0x02); // verbatim
            for s in samples.iter().skip(channel).step_by(step) {
                b.extend_from_slice(&s.to_be_bytes());
            }
        }
        b.extend_from_slice(&crc16(&b).to_be_bytes());
        Some(b)
    }

    /// UTF-8 style number of up to 36 bits.
    pub fn write_number(out: &mut Vec<u8>, v: u64) {
        let v = v & ((1 << 36) - 1);
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        // n bytes hold 5n+1 bits.
        let n = (2..7).find(|n| v < 1 << (5 * n + 1)).unwrap_or(7);
        out.push((0xFF00u16 >> n) as u8 | (v >> (6 * (n - 1))) as u8);
        for i in (0..n - 1).rev() {
            out.push(0x80 | (v >> (6 * i)) as u8 & 0x3F);
        }
    }

    const fn crc_table(poly: u16, width: u32) -> [u16; 256] {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u16) << (width - 8);
            let mut bit = 0;
            while bit < 8 {
                c = if c >> (width - 1) & 1 == 1 { c << 1 ^ poly } else { c << 1 };
                bit += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    }

    fn crc8(data: &[u8]) -> u8 {
        const TABLE: [u16; 256] = crc_table(0x07, 8);
        data.iter().fold(0, |c, b| TABLE[usize::from(c ^ b)] as u8)
    }

    fn crc16(data: &[u8]) -> u16 {
        const TABLE: [u16; 256] = crc_table(0x8005, 16);
        data.iter()
            .fold(0, |c, b| c << 8 ^ TABLE[usize::from((c >> 8) as u8 ^ b)])
    }
}
