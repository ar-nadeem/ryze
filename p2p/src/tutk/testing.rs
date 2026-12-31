//! Shared by the tests of this module.

pub(crate) fn unhex(s: &str) -> Vec<u8> {
    let digits: Vec<u8> = s.bytes().filter(u8::is_ascii_hexdigit).collect();
    let digit = |b: u8| (b as char).to_digit(16).unwrap() as u8;
    assert_eq!(digits.len() % 2, 0);
    digits
        .chunks(2)
        .map(|d| digit(d[0]) << 4 | digit(d[1]))
        .collect()
}

/// A field of a vector file; `-` is empty.
pub(crate) fn hex(s: &str) -> Vec<u8> {
    if s == "-" { vec![] } else { unhex(s) }
}

/// A comma-separated list of fields.
pub(crate) fn hexes(s: &str) -> Vec<Vec<u8>> {
    match s {
        "-" => vec![],
        _ => s.split(',').map(hex).collect(),
    }
}

/// Inputs and outputs of go2rtc, the reference, one case per line: a name, then
/// fields separated by spaces.
pub(crate) struct Vectors(pub Vec<Vec<String>>);

impl Vectors {
    pub fn load(file: &str) -> Vectors {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/vectors")
            .join(file);
        let text = std::fs::read_to_string(path).unwrap();
        let split = |line: &str| line.split(' ').map(String::from).collect();
        Vectors(text.lines().map(split).collect())
    }

    /// The fields of every case called `name`. There must be some.
    pub fn rows(&self, name: &str, fields: usize) -> impl Iterator<Item = &[String]> {
        let rows: Vec<_> = self.0.iter().filter(|r| r[0] == name).collect();
        assert!(!rows.is_empty(), "no {name}");
        assert!(rows.iter().all(|r| r.len() == fields + 1), "{name}");
        rows.into_iter().map(|r| &r[1..])
    }
}

/// A loopback address that no other test uses, so tests can share the fixed
/// ports. Test runs at the same time get different ranges.
pub(crate) fn test_ip() -> std::net::IpAddr {
    use std::sync::atomic::{AtomicU8, Ordering};
    static NEXT: AtomicU8 = AtomicU8::new(1);
    let pid = std::process::id();
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    [127, (pid >> 10) as u8, (pid >> 2) as u8, n].into()
}
