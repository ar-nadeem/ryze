//! Cloud events, and the picture and video behind each of them.

use crate::wyze::{FetchError, Tokens, api_payload, api_post, value_as_i64, value_as_string};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::collections::HashSet;

const PAGE_SIZE: usize = 20;
const MAX_PAGES: usize = 10;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CloudEvent {
    pub id: String,
    pub mac: String,
    pub ts: i64,
    pub category: i64,
    pub tags: Vec<i64>,
    pub read: bool,
    pub thumbnail_only: bool,
    pub thumbnail_url: String,
    pub video_url: String,
}

impl CloudEvent {
    fn parse(value: &Value) -> Option<Self> {
        let id = value_as_string(value.get("event_id"));
        if id.is_empty() {
            return None;
        }
        let number = |v: Option<&Value>| value_as_i64(v).unwrap_or_default();
        let files = value.get("file_list").and_then(Value::as_array);
        let file = |kind: i64| {
            files
                .into_iter()
                .flatten()
                .filter(|f| value_as_i64(f.get("type")) == Some(kind))
                .map(|f| value_as_string(f.get("url")))
                .find(|url| url.starts_with("http"))
                .unwrap_or_default()
        };
        let tags = value.get("tag_list").and_then(Value::as_array);
        let device = value_as_string(value.get("device_id"));
        Some(Self {
            id,
            mac: if device.is_empty() {
                value_as_string(value.get("device_mac"))
            } else {
                device
            },
            ts: number(value.get("event_ts")),
            category: number(value.get("event_value")),
            tags: tags.into_iter().flatten().filter_map(|t| value_as_i64(Some(t))).collect(),
            read: number(value.get("read_state")) == 1,
            thumbnail_only: number(value.get("thumbnail_only")) == 1,
            thumbnail_url: file(1),
            video_url: file(2),
        })
    }

    /// Some cameras keep their videos in a stream archive rather than in files.
    /// Those can't be played here.
    pub fn has_video(&self) -> bool {
        !self.thumbnail_only && !self.video_url.is_empty()
    }

    /// What happened, most specific first.
    pub fn labels(&self) -> Vec<&'static str> {
        let mut labels: Vec<&'static str> = Vec::new();
        for label in self.tags.iter().filter_map(|&tag| tag_label(tag)) {
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        if labels.contains(&"Face") || labels.contains(&"Unknown face") {
            labels.retain(|l| *l != "Person");
        }
        // A sound, alarm or doorbell press stays worth saying next to a tag.
        if labels.is_empty() || matches!(self.category, 2 | 4 | 5 | 8 | 10 | 11) {
            let category = category_label(self.category);
            if !labels.contains(&category) {
                labels.push(category);
            }
        }
        labels
    }

    /// The group used for filters, icons and notifications.
    pub fn kind(&self) -> &'static str {
        let has = |label| self.labels().contains(&label);
        if has("Smoke alarm") || has("CO alarm") || has("Glass breaking") || has("Gunshot") {
            "alarm"
        } else if has("Doorbell") {
            "doorbell"
        } else if has("Person") || has("Face") || has("Unknown face") {
            "person"
        } else if has("Pet") || has("Bird") {
            "pet"
        } else if has("Vehicle") {
            "vehicle"
        } else if has("Package") || has("Package delivered") || has("Package picked up") {
            "package"
        } else if self.category == 2 {
            "sound"
        } else if has("Motion") {
            "motion"
        } else {
            "other"
        }
    }
}

fn category_label(category: i64) -> &'static str {
    match category {
        1 | 6 | 7 | 13 => "Motion",
        2 => "Sound",
        4 => "Smoke alarm",
        5 => "CO alarm",
        8 => "Smart alert",
        10 => "Doorbell",
        11 => "Automation",
        12 => "Face",
        _ => "Other alert",
    }
}

fn tag_label(tag: i64) -> Option<&'static str> {
    Some(match tag.abs() {
        101 => "Person",
        102 => "Vehicle",
        103 => "Pet",
        104 => "Package",
        1040 => "Package picked up",
        1041 => "Package delivered",
        201 => "Face",
        2_010_000_000 => "Unknown face",
        800_001 => "Crying",
        800_002 => "Barking",
        800_003 => "Meowing",
        800_005 => "Talking",
        800_006 => "Glass breaking",
        800_007 => "Gunshot",
        100_194 | 19_400_000..=19_499_999 => "Bird",
        _ => return None,
    })
}

pub struct EventApi<'a> {
    pub client: &'a Client,
    pub tokens: &'a Tokens,
}

impl EventApi<'_> {
    /// The newest events of a stretch of time, both ends included.
    fn page(&self, macs: &[String], begin: i64, end: i64) -> Result<Value, FetchError> {
        // Offline mode may have been turned on between two pages.
        crate::offline::allow_internet().map_err(FetchError::Other)?;
        let mut body = api_payload(&self.tokens.access_token);
        for (key, value) in [
            ("device_mac_list", json!(macs)),
            ("event_type", json!("1")),
            ("event_value_list", json!([])),
            ("event_tag_list", json!([])),
            ("begin_time", json!(begin)),
            ("end_time", json!(end)),
            ("count", json!(PAGE_SIZE)),
            // Newest first.
            ("order_by", json!(2)),
        ] {
            body.insert(key.to_string(), value);
        }
        let mut reply = api_post(self.client, "/app/v2/device/get_event_list", &body)?;
        Ok(reply["data"].take())
    }

    /// Events of the given cameras, newest first, but not without end.
    pub fn list(&self, macs: &[String], begin: i64, end: i64) -> Result<Vec<CloudEvent>, FetchError> {
        self.list_until(macs, begin, end, MAX_PAGES, |_| false)
    }

    /// The same, for as many pages as it takes to have `enough`.
    pub fn list_until(
        &self,
        macs: &[String],
        begin: i64,
        end: i64,
        max_pages: usize,
        enough: impl Fn(&[CloudEvent]) -> bool,
    ) -> Result<Vec<CloudEvent>, FetchError> {
        let mut events = Vec::new();
        let mut seen = HashSet::new();
        let mut until = end;
        for _ in 0..max_pages {
            let data = self.page(macs, begin, until)?;
            let page = data.get("event_list").and_then(Value::as_array);
            let before = events.len();
            for event in page.into_iter().flatten().filter_map(CloudEvent::parse) {
                until = until.min(event.ts);
                if seen.insert(event.id.clone()) {
                    events.push(event);
                }
            }
            let more = data.get("next_page").and_then(Value::as_bool) == Some(true);
            if !more || events.len() == before || enough(&events) {
                break;
            }
        }
        events.sort_by_key(|e| std::cmp::Reverse(e.ts));
        Ok(events)
    }

    /// Media links expire, so get fresh ones right before using them.
    pub fn refresh(&self, event: &CloudEvent) -> Result<CloudEvent, FetchError> {
        // Wyze refuses a stretch of time without a length.
        let page = self.page(std::slice::from_ref(&event.mac), event.ts - 1000, event.ts + 1000)?;
        let found = page.get("event_list").and_then(Value::as_array).into_iter().flatten();
        let mut found = found.filter_map(CloudEvent::parse).filter(|found| found.id == event.id);
        found.next().ok_or_else(|| FetchError::Other("That event is gone".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_by_type_only() {
        let event = CloudEvent::parse(&json!({
            "event_id": "a", "device_id": "M", "event_value": "2", "event_ts": 5, "tag_list": [101],
            "file_list": [{ "type": 3, "url": "https://x/other" }, { "type": 1, "url": "https://x/p.jpg" }],
        }))
        .unwrap();
        assert_eq!(event.thumbnail_url, "https://x/p.jpg");
        assert!(!event.has_video());
        assert_eq!(event.labels(), ["Person", "Sound"]);
        assert_eq!(event.kind(), "person");
    }

    #[test]
    fn only_files_can_be_played() {
        let event = |more: Value| {
            let mut value = json!({ "event_id": "a", "file_list": [{ "type": "2", "url": "https://x/v.mp4" }] });
            value.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            CloudEvent::parse(&value).unwrap()
        };
        assert!(event(json!({})).has_video());
        assert!(!event(json!({ "thumbnail_only": 1 })).has_video());
        let archived = json!({ "file_list": [], "event_resources": { "resource_type": "kvs", "begin_time": 1, "end_time": 2 } });
        assert!(!event(archived).has_video());
    }

    /// Read-only look at the signed-in account. Prints structure, never
    /// links, names or tokens. Run with `cargo test probe -- --ignored --nocapture`.
    #[test]
    #[ignore = "talks to the real account"]
    fn probe_account() {
        let saved = crate::session::load().expect("not signed in");
        let tokens = Tokens {
            access_token: saved.access_token,
            refresh_token: String::new(), // never refresh: that would sign the app out
            user_id: saved.user_id,
        };
        let client = crate::wyze::make_client().unwrap();
        let text = |e: FetchError| match e {
            FetchError::TokenExpired(m) => format!("expired: {m}"),
            FetchError::Other(m) => m,
        };
        let cameras = crate::wyze::fetch_cameras(&client, &tokens).map_err(text).unwrap();
        let api = EventApi { client: &client, tokens: &tokens };
        let macs: Vec<String> = cameras.iter().map(|c| c.mac.clone()).collect();
        let end: i64 = crate::wyze::now_ms().parse().unwrap();
        let events = api.list(&macs, end - 3 * 86_400_000, end).map_err(text).unwrap();
        println!("{} cameras, {} events", macs.len(), events.len());
        let mut shapes = std::collections::BTreeMap::new();
        for e in &events {
            let host = |u: &str| u.split('/').nth(2).unwrap_or("-").to_string();
            let shape = format!(
                "cat {} tags {:?} thumb_only {} thumb {} video {}",
                e.category, e.tags, e.thumbnail_only, host(&e.thumbnail_url), host(&e.video_url)
            );
            *shapes.entry(shape).or_insert(0) += 1;
        }
        shapes.iter().for_each(|(s, n)| println!("{n:4} x {s}"));
        if let Some(e) = events.iter().find(|e| !e.thumbnail_url.is_empty()) {
            let plain = client.get(&e.thumbnail_url).send().unwrap();
            let kind = plain.headers().get("content-type").cloned();
            println!("thumbnail without token: {} {kind:?}", plain.status());
            let bytes = plain.bytes().unwrap();
            println!("  {} bytes, starts {:02x?}, format {:?}", bytes.len(), &bytes[..bytes.len().min(4)], image::guess_format(&bytes));
        }
        if let Some(e) = events.iter().find(|e| e.has_video()) {
            println!("refresh: {:?}", api.refresh(e).map(|f| f.id == e.id).map_err(text));
            let clip = crate::event_media::clip(&api, e).unwrap();
            println!("clip: {}", crate::live::probe(clip.to_str().unwrap()));
            crate::event_media::clear();
        }
    }

    /// Which event pictures load, by host, age and header. No links printed.
    #[test]
    #[ignore = "talks to the real account"]
    fn probe_pictures() {
        let saved = crate::session::load().expect("not signed in");
        let tokens = Tokens {
            access_token: saved.access_token,
            refresh_token: String::new(),
            user_id: saved.user_id,
        };
        let client = crate::wyze::make_client().unwrap();
        let Ok(cameras) = crate::wyze::fetch_cameras(&client, &tokens) else {
            panic!("no cameras");
        };
        let api = EventApi { client: &client, tokens: &tokens };
        let macs: Vec<String> = cameras.iter().map(|c| c.mac.clone()).collect();
        let end: i64 = crate::wyze::now_ms().parse().unwrap();
        let Ok(events) = api.list(&macs, end - 3 * 86_400_000, end) else {
            panic!("no events");
        };
        let host = |u: &str| u.split('/').nth(2).unwrap_or("-").to_string();
        let mut picked: std::collections::BTreeMap<String, Vec<&CloudEvent>> = Default::default();
        for e in &events {
            picked.entry(host(&e.thumbnail_url)).or_default().push(e);
        }
        let get = |url: &str, token: bool| {
            let mut request = client.get(url).header("User-Agent", crate::wyze::USER_AGENT);
            if token {
                request = request.header("Wyze-Authorization", &tokens.access_token);
            }
            match request.send() {
                Ok(reply) => {
                    let status = reply.status().as_u16();
                    let bytes = reply.bytes().unwrap_or_default();
                    let xml = String::from_utf8_lossy(&bytes);
                    let code = xml.split("<Code>").nth(1).and_then(|c| c.split('<').next());
                    format!("{status}/{}b/{:?}{}", bytes.len(), image::guess_format(&bytes).ok(), code.unwrap_or(""))
                }
                Err(e) => format!("failed: {}", e.without_url()),
            }
        };
        std::thread::scope(|scope| {
            for (host, list) in &picked {
                for i in [0, list.len() / 2, list.len() - 1] {
                    let (e, get, api) = (list[i], &get, &api);
                    scope.spawn(move || {
                        // Only Wyze's own servers may see the token.
                        let wyze = host.ends_with(".wyze.com") || host.ends_with(".wyzecam.com");
                        let with = if wyze { get(&e.thumbnail_url, true) } else { "-".into() };
                        let fresh = api.refresh(e).map(|f| get(&f.thumbnail_url, wyze)).unwrap_or("refresh failed".into());
                        let hours = (end - e.ts) / 3_600_000;
                        println!("{host} {hours}h video {}: plain {} token {with} fresh {fresh}", e.has_video(), get(&e.thumbnail_url, false));
                    });
                }
            }
        });
    }
}
