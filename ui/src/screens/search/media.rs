//! Pictures and clips of events, fetched when someone looks at them.

use std::collections::HashMap;

use leptos::prelude::*;

use crate::{
    api::{EventPicture, EventVideo, FoundEvent},
    media::BlobUrl,
    tauri::invoke_bytes,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Waiting,
    /// The address of the picture.
    Ready(String),
    /// Wyze stored none.
    Missing,
    Failed,
}

/// Pictures fetched so far, until the screen closes. The list and the big view
/// share them.
#[derive(Clone, Copy)]
pub struct Pictures(StoredValue<HashMap<String, Option<BlobUrl>>, LocalStorage>);

impl Pictures {
    pub fn new() -> Self {
        Self(StoredValue::new_local(HashMap::new()))
    }

    fn known(self, key: &str) -> Option<Picture> {
        self.0.try_with_value(|all| {
            all.get(key).map(|url| url.as_ref().map_or(Picture::Missing, |url| Picture::Ready(url.0.clone())))
        })?
    }

    /// What there is without asking.
    pub fn now(self, found: &FoundEvent) -> Picture {
        if !found.event.has_picture {
            return Picture::Missing;
        }
        self.known(&key(found)).unwrap_or(Picture::Waiting)
    }

    pub async fn fetch(self, found: FoundEvent) -> Picture {
        let now = self.now(&found);
        if now != Picture::Waiting {
            return now;
        }
        let key = key(&found);
        let Ok(bytes) = invoke_bytes(EventPicture { mac: found.mac, id: found.event.id }).await else {
            return Picture::Failed;
        };
        let url = (bytes.byte_length() > 0).then(|| BlobUrl::new(&bytes, "")).flatten();
        self.0.try_update_value(|all| {
            // The other one may have been quicker, and its address is in use.
            all.entry(key.clone()).or_insert(url);
        });
        self.known(&key).unwrap_or(Picture::Failed)
    }
}

fn key(found: &FoundEvent) -> String {
    format!("{}/{}", found.mac, found.event.id)
}

pub async fn clip(found: FoundEvent) -> Result<BlobUrl, String> {
    let bytes = invoke_bytes(EventVideo { mac: found.mac, id: found.event.id }).await?;
    let empty = bytes.byte_length() == 0;
    BlobUrl::new(&bytes, "video/mp4").filter(|_| !empty).ok_or_else(|| "The video is empty".to_string())
}
