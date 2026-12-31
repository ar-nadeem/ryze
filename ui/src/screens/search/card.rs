//! One event in the grid.

use leptos::{html, prelude::*, task::spawn_local};

use super::{Found, media::Picture};
use crate::{api::FoundEvent, media::when_seen, ui::*};

#[component]
pub fn Card(found: Found, place: usize, event: FoundEvent) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let picture = RwSignal::new(found.pictures.now(&event));
    if picture.get_untracked() == Picture::Waiting {
        let event = event.clone();
        when_seen(node, move || {
            spawn_local(async move {
                picture.try_set(found.pictures.fetch(event).await);
            });
        });
    }
    let FoundEvent { camera, event, .. } = event;
    let (labels, time) = (event.labels.join(", "), text::time(event.ts));
    let glyph = event.kind.icon();
    let name = format!("{labels}, {camera}, {time}{}", if event.has_video { ", with video" } else { "" });
    let content = move || match picture.get() {
        Picture::Ready(url) => view! { <img alt="" src=url /> }.into_any(),
        Picture::Waiting => view! {
            {icon(glyph)}
            <div class="sheen"></div>
        }
        .into_any(),
        Picture::Missing => view! {
            {icon(glyph)}
            <small>"No picture was stored"</small>
        }
        .into_any(),
        Picture::Failed => view! {
            {icon(glyph)}
            <small>"The picture couldn’t be loaded"</small>
        }
        .into_any(),
    };
    view! {
        <button type="button" class="search-card" aria-label=name on:click=move |_| found.open.set(Some(place))>
            <div class="search-pic" class:skeleton=move || picture.get() == Picture::Waiting node_ref=node>
                {content}
                {event.has_video.then(|| view! { <i class="search-clip">{icon("play")}</i> })}
            </div>
            <b>{labels.clone()}</b>
            <p>
                <span>{camera}</span>
                <time>{time}</time>
            </p>
        </button>
    }
}
