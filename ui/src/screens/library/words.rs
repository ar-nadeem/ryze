//! Dates as people read them, and as numbers to compare.

use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::dom::object;

fn number(date: &Date) -> i32 {
    date.get_full_year() as i32 * 10_000 + (date.get_month() as i32 + 1) * 100 + date.get_date() as i32
}

/// The local day of a time, as 20261229.
pub fn day_number(ts: f64) -> i32 {
    number(&Date::new(&JsValue::from_f64(ts)))
}

/// The day that many days ago. Goes by the calendar, so clock changes don't matter.
pub fn days_ago(days: u32) -> i32 {
    let date = Date::new_0();
    date.set_hours(12);
    day_number(date.get_time() - f64::from(days) * 86_400_000.0)
}

/// The value of a date field, `2026-12-29`.
pub fn field_day(value: &str) -> Option<i32> {
    value.replace('-', "").parse().ok()
}

/// `9:14 PM`
pub fn hour(ts: f64) -> String {
    let options = object(&[("hour", "numeric".into()), ("minute", "2-digit".into())]);
    Date::new(&JsValue::from_f64(ts)).to_locale_time_string_with_options("default", &options).into()
}

/// `Dec 29, 9:14 PM`
pub fn short(ts: f64) -> String {
    let options = object(&[
        ("month", "short".into()),
        ("day", "numeric".into()),
        ("hour", "numeric".into()),
        ("minute", "2-digit".into()),
    ]);
    Date::new(&JsValue::from_f64(ts)).to_locale_string("default", &options).into()
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}
