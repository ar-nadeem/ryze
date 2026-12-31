//! Do Not Disturb: whether it is quiet now, in words. For the notifications
//! and the settings. The rules are those of the Rust side: the start is included,
//! the end is not, and equal times mean all day.

use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::{api::DoNotDisturb, dom::object};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Off,
    AllDay,
    Now,
    Later,
}

/// Minutes since midnight of `22:00`.
fn minutes(text: &str) -> Option<u32> {
    let (hours, minutes) = text.split_once(':')?;
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

pub fn quiet(dnd: &DoNotDisturb, now: u32) -> Quiet {
    let (true, Some(from), Some(to)) = (dnd.on, minutes(&dnd.from), minutes(&dnd.to)) else {
        return Quiet::Off;
    };
    let within = if from < to { from <= now && now < to } else { now >= from || now < to };
    match within {
        _ if from == to => Quiet::AllDay,
        true => Quiet::Now,
        false => Quiet::Later,
    }
}

/// The time of day in minutes.
pub fn now() -> u32 {
    let date = Date::new_0();
    date.get_hours() * 60 + date.get_minutes()
}

/// `22:00` in the user's own format.
pub fn clock(text: &str) -> String {
    let Some(at) = minutes(text) else {
        return text.to_string();
    };
    let date = Date::new_0();
    date.set_hours(at / 60);
    date.set_minutes(at % 60);
    short_time(date.get_time())
}

/// The time without seconds.
pub fn short_time(ts: f64) -> String {
    let options = object(&[("hour", "numeric".into()), ("minute", "2-digit".into())]);
    let time = Date::new(&JsValue::from_f64(ts)).to_locale_time_string_with_options("default", &options);
    time.into()
}

/// What Do Not Disturb is doing, if it is on.
pub fn describe(dnd: &DoNotDisturb, now: u32) -> Option<String> {
    match quiet(dnd, now) {
        Quiet::Off => None,
        Quiet::AllDay => Some("Quiet all day".into()),
        Quiet::Now => Some(format!("Quiet until {}", clock(&dnd.to))),
        Quiet::Later => Some(format!("Quiet from {}", clock(&dnd.from))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(on: bool, from: &str, to: &str, now: &str) -> Quiet {
        quiet(&DoNotDisturb { on, from: from.into(), to: to.into() }, minutes(now).unwrap())
    }

    #[test]
    fn over_midnight() {
        let night = |now| at(true, "22:00", "07:00", now);
        assert_eq!([night("21:59"), night("22:00"), night("03:00")], [Quiet::Later, Quiet::Now, Quiet::Now]);
        assert_eq!(night("07:00"), Quiet::Later);
    }

    #[test]
    fn within_a_day() {
        let day = |now| at(true, "09:00", "17:00", now);
        assert_eq!([day("08:59"), day("09:00"), day("17:00")], [Quiet::Later, Quiet::Now, Quiet::Later]);
    }

    #[test]
    fn off_all_day_and_broken() {
        assert_eq!(at(false, "09:00", "17:00", "12:00"), Quiet::Off);
        assert_eq!(at(true, "08:00", "08:00", "03:00"), Quiet::AllDay);
        assert_eq!(at(true, "25:00", "08:00", "03:00"), Quiet::Off);
    }
}
