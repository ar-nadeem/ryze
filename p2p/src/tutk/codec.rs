//! Codec numbers used in frame trailers.
//! <https://github.com/seydx/tutk_wyze#11-codec-reference>

pub const MPEG4: u8 = 0x4C;
pub const H263: u8 = 0x4D;
pub const H264: u8 = 0x4E;
pub const MJPEG: u8 = 0x4F;
pub const H265: u8 = 0x50;

pub const AAC_RAW: u8 = 0x86;
pub const AAC_ADTS: u8 = 0x87;
pub const AAC_LATM: u8 = 0x88;
pub const PCMU: u8 = 0x89;
pub const PCMA: u8 = 0x8A;
pub const ADPCM: u8 = 0x8B;
pub const PCML: u8 = 0x8C;
pub const SPEEX: u8 = 0x8D;
pub const MP3: u8 = 0x8E;
pub const G726: u8 = 0x8F;
pub const AAC_ALT: u8 = 0x90;
pub const OPUS: u8 = 0x92;

pub(crate) const SAMPLE_RATES: [u32; 9] =
    [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];

pub fn sample_rate_index(sample_rate: u32) -> u8 {
    SAMPLE_RATES
        .iter()
        .position(|&r| r == sample_rate)
        .unwrap_or(3) as u8 // default 16 kHz
}

pub fn samples_per_frame(codec: u8) -> u32 {
    match codec {
        AAC_RAW | AAC_ADTS | AAC_LATM | AAC_ALT => 1024,
        PCMU | PCMA | PCML | ADPCM | SPEEX | G726 => 160,
        MP3 => 1152,
        OPUS => 960,
        _ => 1024,
    }
}

pub fn is_video(codec: u8) -> bool {
    (MPEG4..=H265).contains(&codec)
}

pub fn is_audio(codec: u8) -> bool {
    (AAC_RAW..=OPUS).contains(&codec)
}
