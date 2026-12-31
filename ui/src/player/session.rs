//! Streams from a camera into a video element through Media Source.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use js_sys::{Promise, Uint8Array};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{EventTarget, HtmlVideoElement, MediaSource, MediaSourceReadyState, SourceBuffer, Url};

use super::{
    Deck, State,
    pace::{Clock, Pace, pace},
    packets::{Batch, Step, split},
};
use crate::{
    api::{CloseLive, NextLive, OpenLive, OpenSd},
    dom::{self, now},
    tauri::{invoke, invoke_bytes},
};

/// Seconds a paused stream keeps the camera busy before it lets go.
const PATIENCE: f64 = 15.0;
/// Seconds kept behind the picture, and how much more may pile up first.
const KEEP: f64 = 10.0;
const SPARE: f64 = 20.0;
/// Failures in a row before the player says so.
const TOLERATED: u32 = 3;

pub struct Session {
    deck: Deck,
    video: HtmlVideoElement,
    mac: String,
    /// Unix ms for an SD card, `None` for live.
    from: Cell<Option<f64>>,
    closed: Cell<bool>,
    asleep: Cell<bool>,
    /// When the picture started to move.
    began: Cell<f64>,
    clock: RefCell<Clock>,
}

/// How a stream came to its end.
enum Outcome {
    /// The recording is over, or nobody wants it any more.
    Over,
    /// Paused or hidden for long.
    Sleep,
    /// This PC can't play the format.
    Unsupported,
    Lost {
        why: String,
        progress: bool,
    },
}

/// A stream the backend has open. Closes it when dropped.
struct Opened(u32);

impl Drop for Opened {
    fn drop(&mut self) {
        let id = self.0;
        spawn_local(async move {
            let _ = invoke(CloseLive { id }).await;
        });
    }
}

impl Session {
    pub fn start(deck: Deck, video: HtmlVideoElement, mac: String, from: Option<f64>) -> Rc<Self> {
        let session = Rc::new(Self {
            deck,
            video,
            mac,
            from: Cell::new(from),
            closed: Cell::new(false),
            asleep: Cell::new(false),
            began: Cell::new(0.0),
            clock: RefCell::default(),
        });
        spawn_local(session.clone().run());
        session
    }

    pub fn close(&self) {
        self.closed.set(true);
    }

    /// False after a long pause, when it has let go of the camera.
    pub fn awake(&self) -> bool {
        !self.asleep.get()
    }

    fn live(&self) -> bool {
        self.from.get().is_none()
    }

    /// Live video goes on from now, not from where it was paused.
    pub fn to_newest(&self) {
        if let Some(end) = self.end().filter(|_| self.live()) {
            self.video.set_current_time((end - 0.3).max(0.0));
        }
    }

    pub fn tell_time(&self, time: f64) {
        self.deck.remote.clock.set(self.clock.borrow().at(time));
    }

    /// Nobody can see it, and the settings say to save the effort.
    fn unseen(&self) -> bool {
        document().hidden()
            && self.deck.ctx.settings.with_untracked(|s| s.performance.pause_when_hidden)
    }

    async fn run(self: Rc<Self>) {
        let state = self.deck.remote.state;
        let mut failures = 0;
        let mut undecodable = 0;
        while !self.closed.get() {
            let outcome = self.stream().await;
            if self.closed.get() {
                return;
            }
            let why = match outcome {
                Outcome::Over => return,
                Outcome::Sleep => {
                    self.asleep.set(true);
                    self.remember();
                    while (!self.deck.wants.get_untracked() || self.unseen()) && !self.closed.get() {
                        dom::sleep(200).await;
                    }
                    self.asleep.set(false);
                    if self.closed.get() {
                        return;
                    }
                    state.set(State::Loading);
                    continue;
                }
                Outcome::Unsupported if self.live() => return self.pictures(),
                Outcome::Unsupported => {
                    state.set(State::Failed(
                        "This PC can’t play the camera’s video format. Install “HEVC Video Extensions” from the Microsoft Store, or save the part and open it in another app."
                            .into(),
                    ));
                    return;
                }
                Outcome::Lost { why, progress } => {
                    failures = if progress { 1 } else { failures + 1 };
                    let broken = self.video.error().is_some();
                    undecodable = if broken { undecodable + 1 } else { 0 };
                    why
                }
            };
            if self.live() && undecodable >= TOLERATED {
                return self.pictures();
            }
            self.remember();
            if !self.live() && failures >= 2 {
                state.set(State::Failed(why));
                return;
            }
            if failures >= TOLERATED {
                // Says so, and still keeps trying.
                state.set(State::Failed(why));
            } else if self.deck.wants.get_untracked() {
                state.set(State::Loading);
            }
            let longest = self.deck.ctx.settings.with_untracked(|s| s.network.max_backoff_seconds).max(1);
            let wait = (500 << failures.min(10)).min(longest * 1000);
            let until = now() + f64::from(wait);
            while now() < until && !self.closed.get() {
                dom::sleep(200).await;
            }
        }
    }

    /// Keeps the last picture on screen, and the place on an SD card.
    fn remember(&self) {
        if self.live() {
            self.deck.ctx.stage().keep_picture(&self.mac, &self.video);
        } else if let Some(at) = self.clock.borrow().at(self.video.current_time()) {
            self.from.set(Some(at));
        }
    }

    /// Falls back to single pictures, which any PC can show.
    fn pictures(&self) {
        let _ = self.video.remove_attribute("src");
        self.video.load();
        self.deck.has_sound.set(false);
        self.deck.ctx.use_pictures(&self.mac);
        self.deck.remote.state.set(State::Playing);
    }

    /// One connection, from opening it until it ends for whatever reason.
    async fn stream(&self) -> Outcome {
        let mut progress = false;
        match self.connection(&mut progress).await {
            Ok(outcome) => outcome,
            Err(why) => Outcome::Lost { why, progress },
        }
    }

    async fn connection(&self, progress: &mut bool) -> Result<Outcome, String> {
        let mac = self.mac.clone();
        let id = match self.from.get() {
            None => invoke(OpenLive { mac }).await?,
            Some(start) => invoke(OpenSd { mac, start }).await?,
        };
        let opened = Opened(id);
        if self.closed.get() {
            return Ok(Outcome::Over);
        }
        self.clock.take();
        let mut sink = None::<Sink>;
        let stall = self.deck.ctx.settings.with_untracked(|s| s.network.stall_seconds).max(3);
        let mut heard = now();
        let mut idle_since = None::<f64>;
        loop {
            let body = invoke_bytes(NextLive { id: opened.0 }).await?;
            if self.closed.get() {
                return Ok(Outcome::Over);
            }
            let idle = !self.deck.wants.get_untracked() || self.unseen();
            idle_since = idle.then(|| idle_since.unwrap_or_else(now));
            if idle_since.is_some_and(|since| now() - since > PATIENCE * 1000.0) {
                return Ok(Outcome::Sleep);
            }
            if body.byte_length() == 0 {
                if now() - heard > f64::from(stall) * 1000.0 {
                    return Err("The camera stopped sending video.".into());
                }
                continue;
            }
            heard = now();
            self.deck.received.update_value(|n| *n += f64::from(body.byte_length()));
            let Batch { steps, marks } = split(&body).ok_or("The camera’s video arrived damaged.")?;
            {
                let mut clock = self.clock.borrow_mut();
                marks.iter().for_each(|(start, capture)| clock.mark(*start, *capture));
            }
            for step in steps {
                match step {
                    Step::Header { mime, data } => {
                        if !MediaSource::is_type_supported(&mime) {
                            return Ok(Outcome::Unsupported);
                        }
                        self.deck.has_sound.set(mime.contains(','));
                        match &mut sink {
                            Some(sink) => sink.change(&mime)?,
                            None => sink = Some(Sink::open(&self.video, &mime).await?),
                        }
                        if let Some(sink) = &sink {
                            sink.append(&data).await?;
                        }
                    }
                    Step::Media(data) => {
                        let Some(sink) = &sink else { continue };
                        if sink.append(&data).await.is_err() {
                            // Full, most likely.
                            sink.trim(&self.video, 1.0).await;
                            sink.append(&data).await?;
                        }
                        if self.closed.get() {
                            return Ok(Outcome::Over);
                        }
                        if !*progress {
                            *progress = true;
                            self.began.set(now());
                            if self.deck.wants.get_untracked() {
                                self.deck.run();
                            } else {
                                self.deck.remote.state.set(State::Paused);
                            }
                        }
                    }
                    Step::End => {
                        // The video plays what it has, and then says so itself.
                        if let Some(sink) = &sink {
                            sink.finish();
                        }
                        return Ok(Outcome::Over);
                    }
                }
                if self.video.error().is_some() {
                    return Err("The camera’s video couldn’t be decoded.".into());
                }
            }
            if self.live() && self.deck.ctx.stage().mark_video(&self.mac) {
                self.deck.ctx.paint_status();
            }
            self.keep_up();
            if let Some(sink) = &sink
                && self.oldest().is_some_and(|start| self.video.current_time() - start > KEEP + SPARE)
            {
                sink.trim(&self.video, KEEP).await;
            }
        }
    }

    fn oldest(&self) -> Option<f64> {
        self.video.buffered().start(0).ok()
    }

    fn end(&self) -> Option<f64> {
        let buffered = self.video.buffered();
        buffered.end(buffered.length().checked_sub(1)?).ok()
    }

    /// Stays close to live, and gets over holes.
    fn keep_up(&self) {
        let Some(end) = self.end() else { return };
        let at = self.video.current_time();
        let buffered = self.video.buffered();
        let last = buffered.start(buffered.length() - 1).unwrap_or(0.0);
        // Stuck in front of a hole, or of a stream that doesn't begin at zero.
        let inside = (0..buffered.length())
            .any(|i| buffered.start(i).is_ok_and(|s| s <= at + 0.05) && buffered.end(i).is_ok_and(|e| at < e - 0.02));
        if !inside && last > at {
            self.video.set_current_time(last + 0.01);
            return;
        }
        if !self.live() || self.video.paused() {
            return;
        }
        let behind = end - at;
        // What piled up while the decoder started goes at once; nobody has
        // watched long enough to mind a jump.
        if behind > 0.9 && now() - self.began.get() < 2500.0 {
            self.video.set_current_time(end - 0.3);
            return;
        }
        match pace(behind, self.video.playback_rate()) {
            Pace::Jump => {
                self.video.set_playback_rate(1.0);
                self.video.set_current_time(end - 0.3);
            }
            Pace::Rate(rate) if self.video.playback_rate() != rate => self.video.set_playback_rate(rate),
            Pace::Rate(_) => {}
        }
    }
}

/// The browser's end of a stream.
struct Sink {
    source: MediaSource,
    buffer: SourceBuffer,
    mime: RefCell<String>,
}

impl Sink {
    async fn open(video: &HtmlVideoElement, mime: &str) -> Result<Self, String> {
        let source = MediaSource::new().map_err(sentence)?;
        let url = Url::create_object_url_with_source(&source).map_err(sentence)?;
        let ready = once(&source, "sourceopen");
        video.set_src(&url);
        let _ = JsFuture::from(ready).await;
        let _ = Url::revoke_object_url(&url);
        let buffer = source.add_source_buffer(mime).map_err(sentence)?;
        source.set_duration(f64::INFINITY);
        Ok(Self { source, buffer, mime: RefCell::new(mime.to_string()) })
    }

    fn change(&self, mime: &str) -> Result<(), String> {
        if *self.mime.borrow() != mime {
            self.buffer.change_type(mime).map_err(sentence)?;
            self.mime.replace(mime.to_string());
        }
        Ok(())
    }

    async fn append(&self, data: &Uint8Array) -> Result<(), String> {
        let done = once(&self.buffer, "updateend");
        self.buffer.append_buffer_with_array_buffer_view(data).map_err(sentence)?;
        let _ = JsFuture::from(done).await;
        Ok(())
    }

    /// Forgets everything but the last `keep` seconds before the picture.
    async fn trim(&self, video: &HtmlVideoElement, keep: f64) {
        let to = video.current_time() - keep;
        if to <= 0.0 || self.buffer.updating() {
            return;
        }
        let done = once(&self.buffer, "updateend");
        if self.buffer.remove(0.0, to).is_ok() {
            let _ = JsFuture::from(done).await;
        }
    }

    fn finish(&self) {
        if self.source.ready_state() == MediaSourceReadyState::Open {
            let _ = self.source.end_of_stream();
        }
    }
}

/// Resolves at the next event of this name. When the target goes away first,
/// both are collected together.
fn once(target: &EventTarget, event: &str) -> Promise {
    Promise::new(&mut |done, _| {
        let options = web_sys::AddEventListenerOptions::new();
        options.set_once(true);
        let _ = target.add_event_listener_with_callback_and_add_event_listener_options(event, &done, &options);
    })
}

fn sentence(error: JsValue) -> String {
    leptos::logging::warn!("video: {error:?}");
    "The video couldn’t be played.".into()
}
