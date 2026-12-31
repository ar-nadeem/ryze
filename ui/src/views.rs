//! Saved views: which cameras to show and how. Kept in the web view's own storage.

use js_sys::{JSON, Reflect};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_wasm_bindgen::Serializer;

const KEY: &str = "views";
pub const ALL: &str = "all";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub id: String,
    pub name: String,
    /// In order: first those on screen, tile by tile, then the others. `None`
    /// means all of them.
    pub cameras: Option<Vec<String>>,
    pub mode: Mode,
    pub cycle: bool,
    pub secs: u32,
    /// Tiles whose camera stays on screen while the other tiles cycle.
    #[serde(default)]
    pub pinned: Vec<usize>,
    /// Only in views saved by older versions: how many of the cameras on screen
    /// take turns. The others, which come first, stay.
    #[serde(default, skip_serializing)]
    moving: Option<usize>,
}

/// Cameras on screen at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "all")]
    All,
    #[serde(rename = "4")]
    Four,
    #[serde(rename = "3")]
    Three,
    #[serde(rename = "2")]
    Two,
    #[serde(rename = "1")]
    One,
}

impl Mode {
    pub fn size(self) -> Option<usize> {
        match self {
            Self::All => None,
            Self::Four => Some(4),
            Self::Three => Some(3),
            Self::Two => Some(2),
            Self::One => Some(1),
        }
    }
}

impl View {
    fn all() -> Self {
        Self { id: ALL.into(), name: "All cameras".into(), cameras: None, mode: Mode::All, cycle: false, secs: 10, pinned: Vec::new(), moving: None }
    }

    pub fn new() -> Self {
        let id = window().crypto().map(|c| c.random_uuid()).unwrap_or_default();
        Self { id, name: String::new(), cameras: Some(Vec::new()), mode: Mode::Four, ..Self::all() }
    }

    fn valid(&self) -> bool {
        (3..=120).contains(&self.secs) && self.moving != Some(0) && (self.id == ALL) == self.cameras.is_none()
    }

    pub fn is_all(&self) -> bool {
        self.id == ALL
    }

    /// Brings a view that an older version saved up to date.
    fn modern(mut self) -> Self {
        if let Some(moving) = self.moving.take() {
            self.pinned = (0..self.mode.size().unwrap_or(4).saturating_sub(moving)).collect();
        }
        self
    }

    /// The tiles that keep their camera while the others cycle, in order. At
    /// least one tile always cycles.
    pub fn pins(&self) -> Vec<usize> {
        let Some(size) = self.mode.size().filter(|_| self.cycle) else {
            return Vec::new();
        };
        let mut pins: Vec<usize> = (0..size).filter(|tile| self.pinned.contains(tile)).collect();
        pins.truncate(size - 1);
        pins
    }

    /// Of the cameras on screen, how many stay and how many take turns.
    pub fn split(&self) -> Option<(usize, usize)> {
        let (size, stay) = (self.mode.size()?, self.pins().len());
        Some((stay, size - stay))
    }

    pub fn pages(&self, total: usize) -> usize {
        match self.split() {
            Some((stay, moving)) if total > stay + moving => (total - stay).div_ceil(moving),
            _ => 1,
        }
    }

    /// Which of `total` cameras are on this page, tile by tile.
    pub fn slots(&self, total: usize, page: usize) -> Vec<usize> {
        let Some((stay, moving)) = self.split().filter(|_| self.pages(total) > 1) else {
            return (0..total).collect();
        };
        let pins = self.pins();
        let others: Vec<usize> = (0..total).filter(|n| !pins.contains(n)).collect();
        // While cycling, the last page is filled up from the first.
        let mut turn = (page * moving..).take(moving).filter(|n| self.cycle || *n < others.len());
        (0..stay + moving)
            .filter_map(|tile| if pins.contains(&tile) { Some(tile) } else { turn.next().map(|n| others[n % others.len()]) })
            .collect()
    }

    /// Keeps the camera of a tile on screen, or lets the tile cycle again.
    pub fn pin(&mut self, tile: usize, on: bool) {
        let mut pins = self.pins();
        pins.retain(|t| *t != tile);
        if on {
            pins.push(tile);
        }
        // Tiles that are gone for now may come back with another layout.
        let size = self.mode.size().unwrap_or(0);
        pins.extend(self.pinned.iter().filter(|t| **t >= size));
        pins.sort_unstable();
        self.pinned = pins;
    }

    /// One more or one less tile that cycles.
    pub fn step_moving(&mut self, up: bool) {
        let pins = self.pins();
        let tile = if up { pins.last().copied() } else { (0..).find(|t| !pins.contains(t)) };
        if let Some(tile) = tile {
            self.pin(tile, !up);
        }
    }

    /// Puts a camera at a place. If it was in the view already, the two change
    /// places; if not, it replaces what was on that tile. Among the cameras
    /// behind the tiles there is always room for one more.
    pub fn put(&mut self, mac: &str, at: usize) {
        let size = self.mode.size().unwrap_or(usize::MAX);
        let macs = self.cameras.get_or_insert_default();
        match macs.iter().position(|m| m == mac) {
            Some(from) if from == at => {}
            Some(from) if at < macs.len() => {
                macs.swap(from, at);
                // Whoever stays, stays on the new tile as well.
                if from < size && at < size && self.pinned.contains(&from) != self.pinned.contains(&at) {
                    for tile in &mut self.pinned {
                        *tile = if *tile == from { at } else if *tile == at { from } else { *tile };
                    }
                }
            }
            Some(_) => {
                self.take_out(mac);
                self.cameras.get_or_insert_default().push(mac.into());
            }
            None if at < macs.len() && at < size => macs[at] = mac.into(),
            None => macs.insert(at.min(macs.len()), mac.into()),
        }
    }

    /// Takes a camera out. The next one in line takes over its tile, so that the
    /// others can stay where they are.
    pub fn take_out(&mut self, mac: &str) {
        let size = self.mode.size().unwrap_or(usize::MAX);
        let macs = self.cameras.get_or_insert_default();
        let Some(at) = macs.iter().position(|m| m == mac) else { return };
        if at >= size {
            macs.remove(at);
            return;
        }
        self.pinned.retain(|tile| *tile != at);
        if macs.len() > size {
            macs[at] = macs.remove(size);
        } else {
            macs.remove(at);
            self.pinned.iter_mut().filter(|tile| **tile > at && **tile < size).for_each(|tile| *tile -= 1);
        }
    }
}

/// The next interval up or down: single seconds up to ten, then fives.
pub fn stepped(secs: u32, up: bool) -> u32 {
    let step = if if up { secs < 10 } else { secs <= 10 } { 1 } else { 5 };
    if up { (secs + step).min(120) } else { secs.saturating_sub(step).max(3) }
}

#[derive(Clone, Copy)]
pub struct Views {
    /// The first one is always "All cameras".
    pub list: RwSignal<Vec<View>>,
    pub active_id: RwSignal<String>,
    pub active: Memo<View>,
}

impl Views {
    pub fn load() -> Self {
        let (list, active) = read().unwrap_or_default();
        let list = RwSignal::new(with_all_first(list));
        let active_id = RwSignal::new(active);
        let active = Memo::new(move |_| {
            let id = active_id.read();
            list.with(|list| list.iter().find(|v| v.id == *id).unwrap_or(&list[0]).clone())
        });
        Self { list, active_id, active }
    }

    pub fn save(self) {
        #[derive(Serialize)]
        struct Saved<'a> {
            views: &'a [View],
            active: &'a str,
        }
        let list = self.list.read_untracked();
        let active = self.active_id.read_untracked();
        let saved = Saved { views: &list, active: &active };
        let text = saved.serialize(&Serializer::json_compatible()).ok().and_then(|value| JSON::stringify(&value).ok());
        if let (Some(text), Ok(Some(storage))) = (text, window().local_storage()) {
            let _ = storage.set_item(KEY, &String::from(text));
        }
    }

    /// Changes the active view and saves it.
    pub fn change(self, change: impl FnOnce(&mut View)) {
        let id = self.active.with_untracked(|v| v.id.clone());
        self.list.update(|list| {
            if let Some(view) = list.iter_mut().find(|v| v.id == id) {
                change(view);
            }
        });
        self.save();
    }
}

fn read() -> Option<(Vec<View>, String)> {
    let text = window().local_storage().ok()??.get_item(KEY).ok()??;
    let saved = JSON::parse(&text).ok()?;
    let list = Reflect::get(&saved, &KEY.into()).ok()?;
    // One broken view should not take the others with it.
    let list = js_sys::try_iter(&list)
        .ok()??
        .flatten()
        .filter_map(|value| serde_wasm_bindgen::from_value::<View>(value).ok())
        .filter(View::valid)
        .map(View::modern)
        .collect();
    let active = Reflect::get(&saved, &"active".into()).ok()?.as_string();
    Some((list, active.unwrap_or_default()))
}

fn with_all_first(mut list: Vec<View>) -> Vec<View> {
    if !list.first().is_some_and(View::is_all) {
        list.retain(|v| !v.is_all());
        list.insert(0, View::all());
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_by_one_then_five() {
        assert_eq!([stepped(9, true), stepped(10, true), stepped(118, true)], [10, 15, 120]);
        assert_eq!([stepped(15, false), stepped(10, false), stepped(3, false)], [10, 9, 3]);
    }

    fn view(mode: Mode, pinned: &[usize]) -> View {
        View { mode, cycle: true, pinned: pinned.into(), ..View::all() }
    }

    fn of(cameras: &str, pinned: &[usize]) -> View {
        let cameras = Some(cameras.chars().map(String::from).collect());
        View { cameras, ..view(Mode::Four, pinned) }
    }

    fn order(view: &View) -> String {
        view.cameras.as_ref().unwrap().concat()
    }

    #[test]
    fn pinned_tiles_keep_their_camera() {
        // The first two.
        let top = view(Mode::Four, &[0, 1]);
        assert_eq!((top.pages(6), top.slots(6, 0), top.slots(6, 1)), (2, vec![0, 1, 2, 3], vec![0, 1, 4, 5]));
        // Any others.
        let last = view(Mode::Four, &[3]);
        assert_eq!((last.pages(6), last.slots(6, 0), last.slots(6, 1)), (2, vec![0, 1, 2, 3], vec![4, 5, 0, 3]));
        let corners = view(Mode::Four, &[3, 0]);
        assert_eq!((corners.slots(6, 0), corners.slots(6, 1)), (vec![0, 1, 2, 3], vec![0, 4, 5, 3]));
        let three = view(Mode::Four, &[0, 2, 3]);
        assert_eq!((three.pages(6), three.slots(6, 1), three.slots(6, 2)), (3, vec![0, 4, 2, 3], vec![0, 5, 2, 3]));
        // Everything fits.
        assert_eq!((top.pages(4), top.slots(4, 0).len()), (1, 4));
    }

    #[test]
    fn one_tile_always_cycles() {
        assert_eq!(view(Mode::Two, &[0, 1, 3]).pins(), [0]);
        assert_eq!(view(Mode::One, &[0]).slots(3, 2), [2]);
        assert!(view(Mode::All, &[0]).pins().is_empty());
        // Without cycling, pages are plain pages.
        let still = View { cycle: false, ..view(Mode::Four, &[1]) };
        assert_eq!((still.pages(6), still.slots(6, 1)), (2, vec![4, 5]));
    }

    #[test]
    fn pins_come_back_with_their_tiles() {
        let mut v = view(Mode::Two, &[3]);
        v.pin(1, true);
        assert_eq!(v.pins(), [1]);
        v.mode = Mode::Four;
        assert_eq!(v.pins(), [1, 3]);
        v.step_moving(false);
        assert_eq!(v.pins(), [0, 1, 3]);
        v.step_moving(true);
        v.pin(1, false);
        assert_eq!(v.pins(), [0]);
    }

    #[test]
    fn older_views_behave_as_before() {
        let old = |mode, moving| View { moving, ..view(mode, &[]) }.modern();
        assert_eq!(old(Mode::Four, Some(2)).slots(6, 1), [0, 1, 4, 5]);
        assert_eq!(old(Mode::Four, Some(1)).slots(6, 2), [0, 1, 2, 5]);
        assert_eq!(old(Mode::Four, Some(3)).slots(6, 1), [0, 4, 5, 1]);
        assert_eq!(old(Mode::Four, None).slots(6, 1), [4, 5, 0, 1]);
        // More than fits on screen means all of them.
        assert_eq!((old(Mode::Two, Some(4)).pages(6), old(Mode::Two, Some(4)).slots(6, 2)), (3, vec![4, 5]));
        assert_eq!(old(Mode::Four, Some(2)).moving, None);
    }

    #[test]
    fn cameras_change_places() {
        let mut v = of("abcdef", &[1]);
        v.put("b", 3); // Takes its pin along.
        assert_eq!((order(&v), v.pins()), ("adcbef".into(), vec![3]));
        v.put("f", 3); // From the line onto a tile that stays.
        assert_eq!((order(&v), v.pins()), ("adcfeb".into(), vec![3]));
        v.put("x", 0); // New ones replace,
        assert_eq!(order(&v), "xdcfeb");
        v.put("a", 5); // or line up.
        assert_eq!(order(&v), "xdcfeab");
        v.put("y", 99);
        assert_eq!(order(&v), "xdcfeaby");
        v.put("c", 2);
        assert_eq!(order(&v), "xdcfeaby");
    }

    #[test]
    fn the_next_in_line_takes_over() {
        let mut v = of("abcdef", &[0, 3]);
        v.take_out("a");
        assert_eq!((order(&v), v.pins()), ("ebcdf".into(), vec![3]));
        v.take_out("f");
        v.take_out("b"); // Nobody left in line.
        assert_eq!((order(&v), v.pins()), ("ecd".into(), vec![2]));
        v.take_out("nobody");
        // Onto an empty tile.
        v.put("e", 3);
        assert_eq!((order(&v), v.pins()), ("cde".into(), vec![1]));
    }

    #[test]
    fn all_cameras_comes_first() {
        let mine = View { id: "a".into(), cameras: Some(vec![]), ..View::all() };
        let list = with_all_first(vec![mine]);
        assert!(list[0].is_all() && list.len() == 2 && list.iter().all(View::valid));
    }
}
