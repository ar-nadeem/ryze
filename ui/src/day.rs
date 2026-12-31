//! One day, and the part of it that the timeline shows. Times are Unix
//! milliseconds.

use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::{api::SdClip, dom::object};

pub const SECOND: f64 = 1_000.0;
pub const MINUTE: f64 = 60.0 * SECOND;
pub const HOUR: f64 = 60.0 * MINUTE;
/// The camera counts in minutes, so closer than this shows nothing new.
const CLOSEST: f64 = 5.0 * MINUTE;

/// From midnight to midnight here, so 23 or 25 hours twice a year.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day {
    pub start: f64,
    pub end: f64,
}

fn date(ts: f64) -> Date {
    Date::new(&JsValue::from_f64(ts))
}

fn midnight(year: u32, month: i32, day: i32) -> f64 {
    Date::new_with_year_month_day(year, month, day).get_time()
}

impl Day {
    pub fn of(ts: f64) -> Self {
        Self::shifted(ts, 0)
    }

    pub fn today() -> Self {
        Self::of(Date::now())
    }

    pub fn moved(self, days: i32) -> Self {
        Self::shifted(self.start, days)
    }

    fn shifted(ts: f64, days: i32) -> Self {
        let d = date(ts);
        let at = |days: i32| midnight(d.get_full_year(), d.get_month() as i32, d.get_date() as i32 + days);
        Self { start: at(days), end: at(days + 1) }
    }

    pub fn length(self) -> f64 {
        self.end - self.start
    }

    pub fn contains(self, ts: f64) -> bool {
        ts >= self.start && ts < self.end
    }

    /// `2026-12-29`, for a date field.
    pub fn field(self) -> String {
        let d = date(self.start);
        format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
    }

    pub fn from_field(text: &str) -> Option<Self> {
        let mut parts = text.split('-').map(|part| part.parse::<i32>().ok());
        let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
        // Someone typing a year passes through 0002 and 0020.
        let start = midnight(u32::try_from(year).ok().filter(|y| *y >= 2000)?, month - 1, day);
        start.is_finite().then(|| Self::of(start))
    }
}

/// `14:05` or `2:05 PM`, whichever the user has.
pub fn clock(ts: f64) -> String {
    let options = object(&[("hour", "numeric".into()), ("minute", "2-digit".into())]);
    date(ts).to_locale_time_string_with_options("default", &options).into()
}

/// "2 h 5 min", "3 min 20 s", "40 s".
pub fn duration(ms: f64) -> String {
    let s = (ms / SECOND).round().max(0.0) as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// A day from `text::day` in the middle of a sentence.
pub fn on(day: &str) -> String {
    match day {
        "Today" => "today".into(),
        "Yesterday" => "yesterday".into(),
        date => format!("on {date}"),
    }
}

/// The part of the day on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub from: f64,
    pub span: f64,
}

impl Window {
    pub fn whole(day: Day) -> Self {
        Self { from: day.start, span: day.length() }
    }

    fn within(self, day: Day) -> Self {
        let span = self.span.clamp(CLOSEST, day.length());
        Self { from: self.from.clamp(day.start, day.end - span), span }
    }

    /// Zooms by `factor` (above 1 is closer), and keeps `around` where it is.
    pub fn zoomed(self, factor: f64, around: f64, day: Day) -> Self {
        let span = (self.span / factor).clamp(CLOSEST, day.length());
        let place = self.place(around).clamp(0.0, 1.0);
        let around = self.at(place);
        Self { from: around - place * span, span }.within(day)
    }

    pub fn moved(self, by: f64, day: Day) -> Self {
        Self { from: self.from + by, ..self }.within(day)
    }

    /// Moves only when `ts` is outside.
    pub fn showing(self, ts: f64, day: Day) -> Self {
        let place = self.place(ts);
        if (0.0..=1.0).contains(&place) {
            return self;
        }
        Self { from: ts - self.span * 0.5, ..self }.within(day)
    }

    /// 0 is the left edge, 1 the right.
    pub fn place(self, ts: f64) -> f64 {
        (ts - self.from) / self.span
    }

    pub fn at(self, place: f64) -> f64 {
        self.from + place * self.span
    }

    pub fn closest(self) -> bool {
        self.span <= CLOSEST
    }

    /// Times for labels, at most `room` of them.
    pub fn ticks(self, day: Day, room: f64) -> Vec<f64> {
        const STEPS: [f64; 11] = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 180.0, 240.0, 360.0];
        let step = STEPS
            .into_iter()
            .map(|minutes| minutes * MINUTE)
            .find(|step| self.span / step <= room.max(2.0))
            .unwrap_or(12.0 * HOUR);
        let first = ((self.from - day.start) / step).ceil() as i64;
        (first..).map(|n| day.start + n as f64 * step).take_while(|ts| *ts <= self.from + self.span).collect()
    }
}

// ---- What was recorded ----

pub fn recorded_at(clips: &[SdClip], ts: f64) -> bool {
    clips.iter().any(|c| ts >= c.start && ts < c.end)
}

/// Where playing can start: there, or at the next recording, or shortly before
/// the end of the last one.
pub fn playable(clips: &[SdClip], ts: f64) -> Option<f64> {
    match clips.iter().find(|c| ts < c.end) {
        Some(next) => Some(ts.max(next.start)),
        None => clips.last().map(|c| c.start.max(c.end - MINUTE)),
    }
}

/// What a click means. A short recording is drawn wider than it lasts, so just
/// after one (within `reach`) still means that one.
pub fn aimed(clips: &[SdClip], ts: f64, reach: f64) -> f64 {
    if recorded_at(clips, ts) {
        return ts;
    }
    let before = clips.iter().rev().find(|c| c.end <= ts).filter(|c| ts - c.end <= reach);
    let next = clips.iter().find(|c| c.start > ts).map_or(f64::INFINITY, |c| c.start - ts);
    match before {
        // Aimed at the end of a long one, so not back to where it began.
        Some(c) if ts - c.end <= next => c.start.max(c.end - reach.max(MINUTE)),
        _ => ts,
    }
}

/// How much of a part was recorded.
pub fn recorded_between(clips: &[SdClip], from: f64, to: f64) -> f64 {
    clips.iter().map(|c| (c.end.min(to) - c.start.max(from)).max(0.0)).sum()
}

/// The start of the recording before or after this moment.
pub fn neighbour(clips: &[SdClip], ts: f64, forward: bool) -> Option<f64> {
    if forward {
        return clips.iter().map(|c| c.start).find(|start| *start > ts + SECOND);
    }
    // Back goes to the start of this one first, as in a music player.
    clips.iter().rev().map(|c| c.start).find(|start| *start < ts - 3.0 * SECOND)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Day = Day { start: 0.0, end: 24.0 * HOUR };

    fn clips() -> Vec<SdClip> {
        [(1.0, 2.0), (3.0, 5.0)].map(|(a, b)| SdClip { start: a * HOUR, end: b * HOUR }).into()
    }

    #[test]
    fn zoom_keeps_its_place() {
        let near = Window::whole(DAY).zoomed(4.0, 6.0 * HOUR, DAY);
        assert_eq!(near.span, 6.0 * HOUR);
        assert!((near.place(6.0 * HOUR) - 0.25).abs() < 1e-9);
        assert_eq!(near.zoomed(0.01, 6.0 * HOUR, DAY), Window::whole(DAY));
        assert!(near.zoomed(1e9, 6.0 * HOUR, DAY).closest());
    }

    #[test]
    fn stays_inside_the_day() {
        let near = Window::whole(DAY).zoomed(4.0, 0.0, DAY);
        assert_eq!(near.moved(-HOUR, DAY).from, 0.0);
        assert_eq!(near.moved(99.0 * HOUR, DAY).from, 18.0 * HOUR);
        assert_eq!(near.showing(HOUR, DAY), near);
        assert_eq!(near.showing(12.0 * HOUR, DAY).from, 9.0 * HOUR);
    }

    #[test]
    fn ticks_fit() {
        let whole = Window::whole(DAY);
        assert_eq!(whole.ticks(DAY, 12.0).len(), 13);
        assert_eq!(whole.ticks(DAY, 5.0), [0.0, 6.0, 12.0, 18.0, 24.0].map(|h| h * HOUR));
        let near = Window { from: 90.0 * MINUTE, span: 10.0 * MINUTE };
        assert_eq!(near.ticks(DAY, 5.0).first(), Some(&(90.0 * MINUTE)));
    }

    #[test]
    fn plays_from_the_next_recording() {
        let clips = clips();
        assert_eq!(playable(&clips, 1.5 * HOUR), Some(1.5 * HOUR));
        assert_eq!(playable(&clips, 2.5 * HOUR), Some(3.0 * HOUR));
        assert_eq!(playable(&clips, 9.0 * HOUR), Some(5.0 * HOUR - MINUTE));
        assert_eq!(playable(&[], 9.0), None);
        assert!(recorded_at(&clips, HOUR) && !recorded_at(&clips, 2.0 * HOUR));
        assert_eq!(recorded_between(&clips, 1.5 * HOUR, 4.0 * HOUR), 1.5 * HOUR);
    }

    #[test]
    fn short_recordings_can_be_hit() {
        let short = [SdClip { start: 0.0, end: 12.0 * SECOND }, SdClip { start: 20.0 * MINUTE, end: 21.0 * MINUTE }];
        assert_eq!(aimed(&short, 2.0 * MINUTE, 5.0 * MINUTE), 0.0);
        assert_eq!(aimed(&short, 8.0 * MINUTE, 5.0 * MINUTE), 8.0 * MINUTE);
        assert_eq!(aimed(&short, 5.0 * SECOND, 5.0 * MINUTE), 5.0 * SECOND);
        // Closer to the one that follows.
        assert_eq!(aimed(&short, 19.0 * MINUTE, 30.0 * MINUTE), 19.0 * MINUTE);
        assert_eq!(aimed(&clips(), 2.01 * HOUR, 5.0 * MINUTE), 2.0 * HOUR - 5.0 * MINUTE);
    }

    #[test]
    fn neighbours() {
        let clips = clips();
        assert_eq!(neighbour(&clips, HOUR, true), Some(3.0 * HOUR));
        assert_eq!(neighbour(&clips, 4.0 * HOUR, true), None);
        assert_eq!(neighbour(&clips, 4.0 * HOUR, false), Some(3.0 * HOUR));
        assert_eq!(neighbour(&clips, 3.0 * HOUR, false), Some(HOUR));
    }

    #[test]
    fn durations() {
        let all = [40.0, 60.0, 200.0, 3600.0, 7500.0].map(|s| duration(s * SECOND));
        assert_eq!(all, ["40 s", "1 min", "3 min 20 s", "1 h", "2 h 5 min"]);
    }
}
