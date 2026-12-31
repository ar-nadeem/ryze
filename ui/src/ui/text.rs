//! Words and numbers for people.

use js_sys::Date;
use wasm_bindgen::JsValue;

use crate::dom::object;

/// `4:07`-style lengths: `04:07`, or `1:04:07` from an hour up.
pub fn length(ms: f64) -> String {
    let s = (ms / 1000.0).max(0.0) as u64;
    let (hours, minutes, seconds) = (s / 3600, s / 60 % 60, s % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes:02}:{seconds:02}") }
}

/// "Today", "Yesterday", or the date in the user's language.
pub fn day(ts: f64) -> String {
    let start = |date: &Date| {
        let day = Date::new(&date.into());
        day.set_hours(0);
        day.set_minutes(0);
        day.set_seconds(0);
        day.set_milliseconds(0);
        day.get_time()
    };
    let date = date(ts);
    match ((start(&Date::new_0()) - start(&date)) / 86_400_000.0).round() as i64 {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => {
            let options = object(&[("weekday", "long".into()), ("month", "long".into()), ("day", "numeric".into())]);
            date.to_locale_date_string("default", &options).into()
        }
    }
}

/// The time of day in the user's own format.
pub fn time(ts: f64) -> String {
    date(ts).to_locale_time_string("default").into()
}

/// Date and time in the user's own format, for over the picture.
pub fn stamp(ts: f64) -> String {
    let date = date(ts);
    format!(
        "{} {}",
        String::from(date.to_locale_date_string("default", &JsValue::UNDEFINED)),
        String::from(date.to_locale_time_string("default"))
    )
}

/// `1.4 GB` and the like.
pub fn bytes(count: f64) -> String {
    match count {
        n if n >= 1e9 => format!("{:.1} GB", n / 1e9),
        n if n >= 1e6 => format!("{:.0} MB", n / 1e6),
        n => format!("{:.0} KB", (n / 1e3).ceil()),
    }
}

/// Wyze reports internal codes; people know the product names.
pub fn model_name(code: &str) -> &str {
    match code {
        "WYZEC1" => "Cam v1",
        "WYZEC1-JZ" => "Cam v2",
        "WYZE_CAKP2JFUS" => "Cam v3",
        "HL_CAM3P" => "Cam v3 Pro",
        "HL_CAM4" => "Cam v4",
        "WYZECP1_JEF" => "Cam Pan",
        "HL_PAN2" => "Cam Pan v2",
        "HL_PAN3" => "Cam Pan v3",
        "HL_PANP" => "Cam Pan Pro",
        "WVOD1" => "Cam Outdoor",
        "HL_WCO2" => "Cam Outdoor v2",
        "GW_GC1" => "Cam OG",
        "GW_GC2" => "Cam OG Telephoto",
        "WYZEDB3" => "Video Doorbell",
        "HL_DB2" => "Video Doorbell v2",
        "GW_BE1" => "Video Doorbell Pro",
        other => other,
    }
}

fn date(ts: f64) -> Date {
    Date::new(&JsValue::from_f64(ts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!([length(-5.0), length(247_900.0), length(3_847_000.0)], ["00:00", "04:07", "1:04:07"]);
    }

    #[test]
    fn sizes() {
        assert_eq!([bytes(1.0), bytes(2.4e6), bytes(1.44e9)], ["1 KB", "2 MB", "1.4 GB"]);
    }
}
