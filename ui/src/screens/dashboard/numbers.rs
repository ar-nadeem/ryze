//! What the dashboard makes of the raw numbers. Tested without a browser.

use crate::api::{Camera, EventKind, FoundEvent, StreamHealth, StreamState};

/// How a camera is doing, in the words of this screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Live,
    Connecting,
    Retrying,
    Offline,
    Unsupported,
}

impl Health {
    /// What the stream says counts; without one, what is known of the camera.
    pub fn of(camera: &Camera, stream: Option<&StreamHealth>) -> Self {
        match stream.map(|s| s.state) {
            _ if !camera.online => Self::Offline,
            Some(StreamState::Live) => Self::Live,
            Some(StreamState::Connecting) => Self::Connecting,
            Some(StreamState::Retrying) => Self::Retrying,
            Some(StreamState::Offline) => Self::Offline,
            Some(StreamState::Unsupported) => Self::Unsupported,
            Some(StreamState::Other) => Self::Connecting,
            None if !camera.streamable => Self::Unsupported,
            None => Self::Connecting,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Connecting => "connecting",
            Self::Retrying => "retrying",
            Self::Offline => "offline",
            Self::Unsupported => "unsupported",
        }
    }

    pub fn label(self, retry_in_ms: Option<f64>) -> String {
        match (self, retry_in_ms) {
            (Self::Live, _) => "Live".into(),
            (Self::Connecting, _) => "Connecting".into(),
            (Self::Retrying, Some(ms)) if ms >= 1000.0 => format!("Next try in {:.0} s", ms / 1000.0),
            (Self::Retrying, _) => "Trying again".into(),
            (Self::Offline, _) => "Offline".into(),
            (Self::Unsupported, _) => "No live video".into(),
        }
    }

    /// Trouble comes first in the list.
    pub fn rank(self) -> u8 {
        match self {
            Self::Retrying => 0,
            Self::Connecting => 1,
            Self::Offline => 2,
            Self::Live => 3,
            Self::Unsupported => 4,
        }
    }
}

/// `1.8 Mbit/s`, `640 kbit/s`
pub fn rate(kbps: f64) -> String {
    if kbps >= 1000.0 { format!("{:.1} Mbit/s", kbps / 1000.0) } else { format!("{kbps:.0} kbit/s") }
}

/// The age of the newest picture.
pub fn age(ms: f64) -> String {
    match ms / 1000.0 {
        s if s < 1.0 => format!("{ms:.0} ms"),
        s if s < 10.0 => format!("{s:.1} s"),
        s if s < 120.0 => format!("{s:.0} s"),
        s => format!("{:.0} min", s / 60.0),
    }
}

/// `4 min ago`
pub fn ago(ms: f64) -> String {
    match (ms / 60_000.0).floor() {
        m if m < 1.0 => "Just now".into(),
        m if m < 60.0 => format!("{m} min ago"),
        m if m < 48.0 * 60.0 => format!("{} h ago", (m / 60.0).floor()),
        m => format!("{} days ago", (m / 1440.0).floor()),
    }
}

/// `412 MB`, `1.2 GB`
pub fn memory(mb: f64) -> String {
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}

pub fn free(gb: f64) -> String {
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

/// Something moved, whatever the cloud thinks it was.
pub fn moved(kind: EventKind) -> bool {
    use EventKind::*;
    matches!(kind, Motion | Person | Pet | Vehicle | Package)
}

/// The newest motion of each camera, the latest first. Cameras without any are
/// left out.
pub fn last_motion(events: &[FoundEvent]) -> Vec<FoundEvent> {
    let mut last: Vec<FoundEvent> = Vec::new();
    for found in events.iter().filter(|f| moved(f.event.kind)) {
        match last.iter_mut().find(|l| l.mac == found.mac) {
            Some(l) if l.event.ts < found.event.ts => *l = found.clone(),
            Some(_) => {}
            None => last.push(found.clone()),
        }
    }
    last.sort_by(|a, b| b.event.ts.total_cmp(&a.event.ts));
    last
}

/// Points of a line through the values, in a box of 100 by 100. The scale
/// starts at zero and leaves some room above, so that small changes stay small.
pub fn points(values: &[f64], slots: usize) -> Vec<(f64, f64)> {
    let top = values.iter().copied().fold(0.0, f64::max) * 1.25;
    let first = slots.saturating_sub(values.len());
    let x = |n: usize| (first + n) as f64 / (slots.max(2) - 1) as f64 * 100.0;
    let y = |v: f64| if top > 0.0 { 100.0 - v / top * 100.0 } else { 100.0 };
    values.iter().enumerate().map(|(n, v)| (x(n), y(*v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::CloudEvent;

    fn event(mac: &str, ts: f64, kind: EventKind) -> FoundEvent {
        let event =
            CloudEvent { id: ts.to_string(), ts, kind, labels: Vec::new(), has_picture: false, has_video: false };
        FoundEvent { mac: mac.into(), camera: mac.into(), event }
    }

    #[test]
    fn finds_the_last_motion() {
        use EventKind::*;
        let all = [
            event("a", 9.0, Sound),
            event("b", 8.0, Motion),
            event("a", 5.0, Person),
            event("a", 7.0, Motion),
            event("c", 1.0, Alarm),
        ];
        let last: Vec<_> = last_motion(&all).iter().map(|f| (f.mac.clone(), f.event.ts)).collect();
        assert_eq!(last, [("b".to_string(), 8.0), ("a".to_string(), 7.0)]);
    }

    #[test]
    fn says_numbers() {
        assert_eq!([rate(640.2), rate(1840.0)], ["640 kbit/s", "1.8 Mbit/s"]);
        assert_eq!([age(40.0), age(2400.0), age(65_000.0), age(300_000.0)], ["40 ms", "2.4 s", "65 s", "5 min"]);
        assert_eq!(
            [ago(5.0), ago(240_000.0), ago(7_300_000.0), ago(2.6e8)],
            ["Just now", "4 min ago", "2 h ago", "3 days ago"]
        );
        assert_eq!(
            [memory(412.0), memory(2048.0), free(212.4), free(3.25), free(2048.0)],
            ["412 MB", "2.0 GB", "212 GB", "3.2 GB", "2.0 TB"]
        );
    }

    #[test]
    fn draws_from_the_right() {
        assert_eq!(points(&[0.0, 8.0], 3), [(50.0, 100.0), (100.0, 20.0)]);
        assert_eq!(points(&[0.0], 3), [(100.0, 100.0)]);
        assert!(points(&[], 3).is_empty());
    }

    #[test]
    fn offline_beats_a_stale_stream() {
        let camera = |online, streamable| Camera { online, streamable, ..Default::default() };
        assert_eq!(Health::of(&camera(false, true), None), Health::Offline);
        assert_eq!(Health::of(&camera(true, false), None), Health::Unsupported);
        assert_eq!(Health::of(&camera(true, true), None), Health::Connecting);
        assert_eq!(Health::Retrying.label(Some(8000.0)), "Next try in 8 s");
    }
}
