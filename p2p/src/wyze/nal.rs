//! Just enough H.264 and H.265 to find keyframes, parameter sets and sizes.

/// Splits an Annex B buffer into NAL units, without start codes.
///
/// Start codes are only looked for up to the fourth byte from the end, so a
/// start code that ends the buffer is part of the last unit's data unless it
/// has four bytes. go2rtc does the same.
pub fn units(annexb: &[u8]) -> Units<'_> {
    let mut units = Units { data: annexb, start: None, pos: 0 };
    units.advance(); // skip anything before the first start code
    units
}

pub struct Units<'a> {
    data: &'a [u8],
    /// Start of the unit that `advance` ends next.
    start: Option<usize>,
    pos: usize,
}

impl<'a> Units<'a> {
    /// Moves behind the next start code and returns the unit before it.
    fn advance(&mut self) -> Option<&'a [u8]> {
        let d = self.data;
        let mut i = self.pos;
        let code = loop {
            if i + 3 >= d.len() {
                i = d.len();
                break 0;
            }
            match (d[i], d[i + 1], d[i + 2], d[i + 3]) {
                (0, 0, 1, _) => break 3,
                (0, 0, 0, 1) => break 4,
                _ => i += 1,
            }
        };
        let unit = self.start.map(|s| &d[s..i]);
        i += code;
        self.start = (i < d.len()).then_some(i);
        // A unit has at least one byte, so the search resumes after it.
        self.pos = i + 1;
        unit
    }
}

impl<'a> Iterator for Units<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        while self.start.is_some() {
            if let Some(unit) = self.advance().filter(|u| !u.is_empty()) {
                return Some(unit);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Vps,
    Sps,
    Pps,
    /// Access unit delimiter.
    Delimiter,
    /// Slice of a picture that can be decoded on its own.
    Key,
    /// Slice of a picture that needs earlier ones.
    Delta,
    Other,
}

pub fn kind(unit: &[u8], h265: bool) -> Kind {
    let Some(&first) = unit.first() else {
        return Kind::Other;
    };
    if h265 {
        match first >> 1 & 0x3F {
            32 => Kind::Vps,
            33 => Kind::Sps,
            34 => Kind::Pps,
            35 => Kind::Delimiter,
            16..=23 => Kind::Key,
            0..=15 => Kind::Delta,
            _ => Kind::Other,
        }
    } else {
        match first & 0x1F {
            1..=4 => Kind::Delta,
            5 => Kind::Key,
            7 => Kind::Sps,
            8 => Kind::Pps,
            9 => Kind::Delimiter,
            _ => Kind::Other,
        }
    }
}

/// What a frame holds, found without reading past the first slice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub key: bool,
    /// Carries the parameter set a decoder has to see first.
    pub starts_stream: bool,
    /// Picture height from the SPS, when there is a readable one.
    pub height: Option<u32>,
}

pub fn summarize(annexb: &[u8], h265: bool) -> Summary {
    let mut out = Summary::default();
    for unit in units(annexb) {
        match kind(unit, h265) {
            Kind::Vps => out.starts_stream = true,
            Kind::Sps => {
                out.starts_stream |= !h265;
                out.height = Sps::parse(unit, h265).map(|s| s.height);
            }
            Kind::Key => {
                out.key = true;
                break;
            }
            Kind::Delta => break,
            _ => {}
        }
    }
    out
}

/// The parts of a sequence parameter set that an MP4 header repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    /// Zero when the cropping makes no sense.
    pub width: u32,
    pub height: u32,
    pub chroma: u8,
    pub luma_bits_minus8: u8,
    pub chroma_bits_minus8: u8,
    /// H.264: profile, compatibility and level. H.265: the first twelve bytes
    /// of profile_tier_level.
    pub profile: Vec<u8>,
    /// H.265 only.
    pub temporal_layers: u8,
    pub temporal_nested: bool,
}

impl Sps {
    pub fn parse(unit: &[u8], h265: bool) -> Option<Self> {
        if h265 { Self::parse_h265(unit) } else { Self::parse_h264(unit) }
    }

    fn parse_h264(unit: &[u8]) -> Option<Self> {
        if unit.first()? & 0x9F != 7 {
            return None;
        }
        let rbsp = unescape(&unit[1..]);
        let mut r = Bits::new(&rbsp);
        let profile = vec![r.bits(8)? as u8, r.bits(8)? as u8, r.bits(8)? as u8];
        r.ue()?; // id
        let (mut chroma, mut separate, mut luma, mut chroma_bits) = (1, false, 0, 0);
        if matches!(profile[0], 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
            chroma = r.ue()?;
            if chroma > 3 {
                return None;
            }
            if chroma == 3 {
                separate = r.flag()?;
            }
            luma = r.ue()?;
            chroma_bits = r.ue()?;
            r.flag()?; // transform bypass
            if r.flag()? {
                for i in 0..if chroma == 3 { 12 } else { 8 } {
                    if r.flag()? {
                        skip_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                    }
                }
            }
        }
        r.ue()?; // log2_max_frame_num
        match r.ue()? {
            0 => {
                r.ue()?;
            }
            1 => {
                r.flag()?;
                r.ue()?;
                r.ue()?;
                for _ in 0..r.ue()? {
                    r.ue()?;
                }
            }
            _ => {}
        }
        r.ue()?; // reference frames
        r.flag()?;
        let width = 16 * (u64::from(r.ue()?) + 1);
        let map_height = 16 * (u64::from(r.ue()?) + 1);
        let progressive = r.flag()?;
        if !progressive {
            r.flag()?;
        }
        r.flag()?; // direct_8x8_inference
        let fields = if progressive { 1 } else { 2 };
        let (x, y) = match chroma {
            1 if !separate => (2, 2 * fields),
            2 if !separate => (2, fields),
            _ => (1, fields),
        };
        let (width, height) = crop(&mut r, width, map_height * fields, x, y)?;
        Some(Self {
            width,
            height,
            chroma: chroma as u8,
            luma_bits_minus8: u8::try_from(luma).ok()?,
            chroma_bits_minus8: u8::try_from(chroma_bits).ok()?,
            profile,
            temporal_layers: 1,
            temporal_nested: false,
        })
    }

    fn parse_h265(unit: &[u8]) -> Option<Self> {
        if unit.len() < 2 || unit[0] & 0xFE != 33 << 1 || unit[1] & 7 == 0 {
            return None;
        }
        let rbsp = unescape(&unit[2..]);
        let mut r = Bits::new(&rbsp);
        r.bits(4)?;
        let sub_layers = r.bits(3)?;
        let temporal_nested = r.flag()?;
        if sub_layers > 6 {
            return None;
        }
        let profile: Vec<u8> = (0..12).map(|_| r.bits(8).map(|b| b as u8)).collect::<Option<_>>()?;
        let mut present = Vec::new();
        for _ in 0..sub_layers {
            present.push((r.flag()?, r.flag()?));
        }
        if sub_layers > 0 {
            for _ in sub_layers..8 {
                r.bits(2)?;
            }
        }
        for (profile, level) in present {
            let bytes = if profile { 11 } else { 0 } + u32::from(level);
            for _ in 0..bytes {
                r.bits(8)?;
            }
        }
        r.ue()?; // id
        let chroma = r.ue()?;
        if chroma > 3 {
            return None;
        }
        if chroma == 3 {
            r.flag()?;
        }
        let width = u64::from(r.ue()?);
        let height = u64::from(r.ue()?);
        let (x, y) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let (width, height) = crop(&mut r, width, height, x, y)?;
        // Absent in a cut-off SPS, whose size is still good.
        let luma = r.ue().unwrap_or(0);
        let chroma_bits = r.ue().unwrap_or(0);
        Some(Self {
            width,
            height,
            chroma: chroma as u8,
            luma_bits_minus8: u8::try_from(luma).unwrap_or(0),
            chroma_bits_minus8: u8::try_from(chroma_bits).unwrap_or(0),
            profile,
            temporal_layers: sub_layers as u8 + 1,
            temporal_nested,
        })
    }
}

/// Reads the optional cropping window and applies it.
fn crop(r: &mut Bits, width: u64, height: u64, x: u64, y: u64) -> Option<(u32, u32)> {
    let mut edges = [0u64; 4];
    if r.flag()? {
        for e in &mut edges {
            *e = u64::from(r.ue()?);
        }
    }
    let size = |full: u64, cut: u64| full.checked_sub(cut).filter(|v| (1..=65535).contains(v));
    let sizes = size(width, x * (edges[0] + edges[1])).zip(size(height, y * (edges[2] + edges[3])));
    let (w, h) = sizes.unwrap_or((0, 0));
    Some((w as u32, h as u32))
}

fn skip_scaling_list(r: &mut Bits, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i64, 8i64);
    for _ in 0..size {
        if next != 0 {
            let v = i64::from(r.ue()?);
            let delta = if v % 2 == 0 { -(v / 2) } else { (v + 1) / 2 };
            next = (last + delta).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

/// Removes the 03 byte that keeps start codes out of the data.
pub fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.data.get(self.pos / 8)?;
            v = v << 1 | u32::from(byte >> (7 - self.pos % 8) & 1);
            self.pos += 1;
        }
        Some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.bits(1).map(|b| b == 1)
    }

    /// Unsigned Exp-Golomb.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(self.bits(zeros)? + ((1u32 << zeros) - 1))
    }
}
