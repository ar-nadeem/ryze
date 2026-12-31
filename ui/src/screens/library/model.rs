//! What is in the library, which part of it is asked for, and where each file
//! goes in the grid. Nothing here needs a browser, so it is tested on its own.

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

use crate::api::{FileKind, FileSource, LibraryItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Recording,
    Replay,
    Sd,
    Clip,
    Event,
    Screenshot,
}

impl Category {
    pub const ALL: [Self; 6] = [Self::Recording, Self::Replay, Self::Sd, Self::Clip, Self::Event, Self::Screenshot];

    pub fn of(item: &LibraryItem) -> Self {
        match item.source {
            _ if item.kind == FileKind::Screenshot => Self::Screenshot,
            FileSource::Clip => Self::Clip,
            // Older clips have the source of their original; the name tells.
            _ if item.name.contains("_clip_") => Self::Clip,
            FileSource::Replay => Self::Replay,
            FileSource::Sd => Self::Sd,
            FileSource::Event => Self::Event,
            _ => Self::Recording,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Replay => "replay",
            Self::Sd => "sd",
            Self::Clip => "clip",
            Self::Event => "event",
            Self::Screenshot => "screenshot",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn one(self) -> &'static str {
        match self {
            Self::Recording => "Recording",
            Self::Replay => "Replay",
            Self::Sd => "SD card",
            Self::Clip => "Clip",
            Self::Event => "Event",
            Self::Screenshot => "Screenshot",
        }
    }

    pub fn many(self) -> &'static str {
        match self {
            Self::Recording => "Recordings",
            Self::Replay => "Replays",
            Self::Sd => "SD card",
            Self::Clip => "Clips",
            Self::Event => "Events",
            Self::Screenshot => "Screenshots",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Recording => "video-camera",
            Self::Replay => "clock-counter-clockwise",
            Self::Sd => "sim-card",
            Self::Clip => "scissors",
            Self::Event => "bell",
            Self::Screenshot => "image",
        }
    }
}

/// A library item with what searching and grouping need, worked out once.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub item: LibraryItem,
    pub category: Category,
    /// The local day, as 20261229.
    pub day: i32,
    /// The camera's MAC address, or its name when the file only has that.
    pub place: String,
    text: String,
}

impl File {
    pub fn new(item: LibraryItem, day: i32) -> Self {
        let category = Category::of(&item);
        let place = if item.mac.is_empty() { format!("name:{}", item.camera) } else { item.mac.clone() };
        let text = format!("{} {} {}", item.name.replace('_', " "), item.name, item.camera).to_lowercase();
        Self { item, category, day, place, text }
    }

    pub fn camera(&self) -> &str {
        if self.item.camera.is_empty() { "Unknown camera" } else { &self.item.camera }
    }

    pub fn is_video(&self) -> bool {
        self.item.kind == FileKind::Video
    }

    /// When the first picture was filmed. The time of a replay is when it was
    /// saved, which is where it ends.
    pub fn starts(&self) -> f64 {
        match (self.item.source, self.category, self.item.seconds) {
            (FileSource::Replay, Category::Replay, Some(seconds)) => self.item.ts - seconds * 1000.0,
            _ => self.item.ts,
        }
    }
}

pub type Files = Arc<Vec<Arc<File>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Largest,
    Longest,
    Name,
}

impl Sort {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Newest, "newest", "Newest first"),
        (Self::Oldest, "oldest", "Oldest first"),
        (Self::Largest, "largest", "Largest first"),
        (Self::Longest, "longest", "Longest first"),
        (Self::Name, "name", "By name"),
    ];

    /// Days only make sense when the files are in order of time.
    pub fn by_day(self) -> bool {
        matches!(self, Self::Newest | Self::Oldest)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub category: Option<Category>,
    /// As in `File::place`. Empty is any.
    pub camera: String,
    pub room: String,
    /// First and last day.
    pub days: Option<(i32, i32)>,
    pub words: String,
    pub sort: Sort,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub files: Files,
    /// How many there would be of each category, in the order of `Category::ALL`.
    pub counts: [usize; 6],
}

pub fn find(all: &[Arc<File>], query: &Query, rooms: &BTreeMap<String, String>) -> Found {
    let words: Vec<String> = query.words.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut counts = [0; 6];
    let mut files: Vec<Arc<File>> = all
        .iter()
        .filter(|f| {
            (query.camera.is_empty() || f.place == query.camera)
                && (query.room.is_empty() || rooms.get(&f.item.mac) == Some(&query.room))
                && query.days.is_none_or(|(from, to)| (from..=to).contains(&f.day))
                && words.iter().all(|word| f.text.contains(word))
        })
        .inspect(|f| counts[f.category as usize] += 1)
        .filter(|f| query.category.is_none_or(|c| c == f.category))
        .cloned()
        .collect();
    let newest =
        |a: &Arc<File>, b: &Arc<File>| b.item.ts.total_cmp(&a.item.ts).then_with(|| b.item.name.cmp(&a.item.name));
    match query.sort {
        Sort::Newest => files.sort_by(newest),
        Sort::Oldest => files.sort_by(|a, b| newest(b, a)),
        Sort::Largest => files.sort_by(|a, b| b.item.bytes.total_cmp(&a.item.bytes).then_with(|| newest(a, b))),
        Sort::Longest => {
            let length = |f: &File| f.item.seconds.unwrap_or(-1.0);
            files.sort_by(|a, b| length(b).total_cmp(&length(a)).then_with(|| newest(a, b)));
        }
        Sort::Name => files.sort_by_cached_key(|f| f.item.name.to_lowercase()),
    }
    Found { files: Arc::new(files), counts }
}

// ---- The grid ----

const GAP: f64 = 16.0;
const LEAST: f64 = 188.0;
/// The two lines of text under a picture, and the space below them.
const CAPTION: f64 = 62.0;
const HEADING: f64 = 44.0;
const BETWEEN_DAYS: f64 = 8.0;

#[derive(Clone, Debug)]
pub enum Row {
    /// The start of a day: its files are the ones in the range.
    Day {
        files: Range<usize>,
        ts: f64,
    },
    Cards {
        first: usize,
        files: Vec<Arc<File>>,
    },
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub top: f64,
    pub height: f64,
    /// Changes when anything in the row does.
    pub key: u64,
    pub row: Row,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub rows: Vec<Placed>,
    pub height: f64,
    pub columns: usize,
}

pub enum Step {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
    PageUp(f64),
    PageDown(f64),
}

impl Layout {
    pub fn new(files: &[Arc<File>], by_day: bool, width: f64) -> Self {
        if width <= 0.0 {
            return Self::default();
        }
        let columns = (((width + GAP) / (LEAST + GAP)) as usize).max(1);
        let card = (width - GAP * (columns - 1) as f64) / columns as f64;
        let row_height = (card * 9.0 / 16.0).round() + CAPTION;
        let mut rows = Vec::new();
        let mut top = 0.0;
        let mut first = 0;
        while first < files.len() {
            let day = files[first].day;
            let count =
                if by_day { files[first..].iter().take_while(|f| f.day == day).count() } else { files.len() - first };
            let end = first + count;
            if by_day {
                let mut hash = DefaultHasher::new();
                (day, top as i64).hash(&mut hash);
                files[first..end].iter().for_each(|f| f.item.id.hash(&mut hash));
                let row = Row::Day { files: first..end, ts: files[first].item.ts };
                rows.push(Placed { top, height: HEADING, key: hash.finish(), row });
                top += HEADING;
            }
            for (n, chunk) in files[first..end].chunks(columns).enumerate() {
                let mut hash = DefaultHasher::new();
                (columns, top as i64, first + n * columns, by_day).hash(&mut hash);
                for file in chunk {
                    let item = &file.item;
                    (&item.id, &item.camera, item.seconds.map(f64::to_bits), item.bytes.to_bits()).hash(&mut hash);
                }
                let row = Row::Cards { first: first + n * columns, files: chunk.to_vec() };
                rows.push(Placed { top, height: row_height, key: hash.finish(), row });
                top += row_height;
            }
            top += BETWEEN_DAYS;
            first = end;
        }
        Self { rows, height: top, columns }
    }

    /// The rows between two heights.
    pub fn between(&self, from: f64, to: f64) -> Range<usize> {
        let start = self.rows.partition_point(|r| r.top + r.height < from);
        let end = self.rows.partition_point(|r| r.top <= to);
        start..end.max(start)
    }

    /// The day at this height, if its heading is out of sight.
    pub fn day_at(&self, top: f64) -> Option<f64> {
        let above = self.rows.partition_point(|r| r.top <= top);
        let heading = self.rows[..above].iter().rev().find(|r| matches!(r.row, Row::Day { .. }))?;
        match heading.row {
            Row::Day { ts, .. } if heading.top + heading.height * 0.6 < top => Some(ts),
            _ => None,
        }
    }

    fn row_of(&self, index: usize) -> Option<usize> {
        self.rows.iter().position(
            |r| matches!(&r.row, Row::Cards { first, files } if (*first..first + files.len()).contains(&index)),
        )
    }

    pub fn place_of(&self, index: usize) -> Option<&Placed> {
        self.row_of(index).map(|row| &self.rows[row])
    }

    /// Where the keyboard goes from a file.
    pub fn step(&self, from: usize, step: Step, count: usize) -> usize {
        let last = count.saturating_sub(1);
        let Some(row) = self.row_of(from) else { return 0 };
        let first_of = |row: &Placed| match &row.row {
            Row::Cards { first, files } => Some((*first, files.len())),
            Row::Day { .. } => None,
        };
        let column = from - first_of(&self.rows[row]).map_or(from, |r| r.0);
        let at = |found: Option<(usize, usize)>| found.map_or(from, |(first, len)| first + column.min(len - 1));
        match step {
            Step::Left => from.saturating_sub(1),
            Step::Right => (from + 1).min(last),
            Step::First => 0,
            Step::Last => last,
            Step::Up => at(self.rows[..row].iter().rev().find_map(first_of)),
            Step::Down => at(self.rows[row + 1..].iter().find_map(first_of)),
            Step::PageUp(height) => {
                let goal = self.rows[row].top - height;
                at(self.rows[..row]
                    .iter()
                    .filter(|r| r.top >= goal)
                    .find_map(first_of)
                    .or_else(|| self.rows[..row].iter().rev().find_map(first_of)))
            }
            Step::PageDown(height) => {
                let goal = self.rows[row].top + height;
                let below = &self.rows[row + 1..];
                at(below
                    .iter()
                    .rev()
                    .filter(|r| r.top <= goal)
                    .find_map(first_of)
                    .or_else(|| below.iter().find_map(first_of)))
            }
        }
    }
}

// ---- Trimming ----

pub const SHORTEST: f64 = 0.5;

/// Moves the start or the end of a selection and keeps it valid.
pub fn trim_to(range: (f64, f64), start: bool, to: f64, length: f64) -> (f64, f64) {
    let (from, end) = range;
    if start {
        (to.clamp(0.0, (end - SHORTEST).max(0.0)), end)
    } else {
        (from, to.clamp((from + SHORTEST).min(length), length))
    }
}

/// `01:23.4`
pub fn exact(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0 + 1e-6) as u64;
    format!("{}.{}", crate::ui::text::length((tenths / 10) as f64 * 1000.0), tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: usize, day: i32, name: &str, source: FileSource) -> Arc<File> {
        let kind = if source == FileSource::Screenshot { FileKind::Screenshot } else { FileKind::Video };
        let item = LibraryItem {
            id: id.to_string(),
            kind,
            mac: format!("CAM{}", id % 2),
            camera: ["Porch", "Garage"][id % 2].into(),
            ts: f64::from(day) * 1000.0 - id as f64,
            seconds: (kind == FileKind::Video).then_some(id as f64),
            bytes: id as f64 * 10.0,
            name: name.into(),
            width: None,
            height: None,
            source,
        };
        Arc::new(File::new(item, day))
    }

    fn some() -> Vec<Arc<File>> {
        vec![
            file(0, 20261229, "Porch_20261229_1.mp4", FileSource::Recording),
            file(1, 20261229, "Garage_clip_20261229_1.mp4", FileSource::Recording),
            file(2, 20261228, "Porch_last30s_20261228_1.mp4", FileSource::Replay),
            file(3, 20261227, "CAM1_20261227_1.png", FileSource::Screenshot),
        ]
    }

    fn ids(found: &Found) -> String {
        found.files.iter().map(|f| f.item.id.as_str()).collect()
    }

    #[test]
    fn tells_clips_from_recordings() {
        let kinds: Vec<_> = some().iter().map(|f| f.category).collect();
        assert_eq!(kinds, [Category::Recording, Category::Clip, Category::Replay, Category::Screenshot]);
    }

    #[test]
    fn filters_and_counts() {
        let (all, rooms) = (some(), BTreeMap::from([("CAM1".to_string(), "Outside".to_string())]));
        let ask = |query: Query| find(&all, &query, &rooms);
        assert_eq!(ids(&ask(Query::default())), "0123");
        let clips = ask(Query { category: Some(Category::Clip), ..Default::default() });
        assert_eq!((ids(&clips).as_str(), clips.counts), ("1", [1, 1, 0, 1, 0, 1]));
        assert_eq!(ids(&ask(Query { room: "Outside".into(), ..Default::default() })), "13");
        assert_eq!(ids(&ask(Query { camera: "CAM0".into(), ..Default::default() })), "02");
        assert_eq!(ids(&ask(Query { days: Some((20261228, 20261229)), ..Default::default() })), "012");
        assert_eq!(ids(&ask(Query { words: " LAST30S porch".into(), ..Default::default() })), "2");
        assert_eq!(ids(&ask(Query { sort: Sort::Oldest, ..Default::default() })), "3210");
        assert_eq!(ids(&ask(Query { sort: Sort::Longest, ..Default::default() })), "2103");
        assert_eq!(ids(&ask(Query { sort: Sort::Name, ..Default::default() })), "3102");
    }

    #[test]
    fn lays_out_days() {
        let files: Vec<_> =
            (0..10).map(|n| file(n, if n < 5 { 20261229 } else { 20261228 }, "x", FileSource::Recording)).collect();
        let layout = Layout::new(&files, true, 3.0 * 200.0 + 2.0 * GAP);
        assert_eq!((layout.columns, layout.rows.len()), (3, 6));
        for pair in layout.rows.windows(2) {
            assert!(pair[1].top >= pair[0].top + pair[0].height);
        }
        let step = |from, step| layout.step(from, step, files.len());
        // 0 1 2 / 3 4 // 5 6 7 / 8 9
        assert_eq!([step(2, Step::Down), step(4, Step::Down), step(6, Step::Up)], [4, 6, 4]);
        assert_eq!([step(0, Step::Up), step(0, Step::Left), step(9, Step::Right), step(9, Step::Down)], [0, 0, 9, 9]);
        assert_eq!([step(0, Step::PageDown(1e6)), step(9, Step::PageUp(1e6)), step(4, Step::Last)], [8, 1, 9]);
        assert_eq!(layout.day_at(0.0), None);
        assert!(layout.day_at(100.0).is_some());
        assert_eq!(layout.between(0.0, 10.0), 0..1);
        assert!(Layout::new(&files, true, 0.0).rows.is_empty());
        assert_eq!(Layout::new(&files, false, 632.0).rows.len(), 4);
    }

    #[test]
    fn keeps_a_trim_valid() {
        assert_eq!(trim_to((2.0, 8.0), true, 9.0, 10.0), (7.5, 8.0));
        assert_eq!(trim_to((2.0, 8.0), true, -1.0, 10.0), (0.0, 8.0));
        assert_eq!(trim_to((2.0, 8.0), false, 1.0, 10.0), (2.0, 2.5));
        assert_eq!(trim_to((2.0, 8.0), false, 99.0, 10.0), (2.0, 10.0));
        assert_eq!(exact(83.46), "01:23.4");
    }
}
