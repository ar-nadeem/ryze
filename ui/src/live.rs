//! Live video. Each camera has a feed: a loop that asks Rust for the next frame
//! and draws it. Frames never touch a signal, and their bytes never enter WASM.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use js_sys::{ArrayBuffer, DataView, Uint8Array};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag, CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement, ImageBitmap};

use crate::{
    ctx::{Ctx, Place},
    dom::{self, now},
    tauri::FrameRequest,
};

const LIVE_FOR: f64 = 6_000.0;
pub const GIVE_UP_AFTER: f64 = 25_000.0;
const HEADER: u32 = 8;
/// Width of the small pictures in the sidebar.
pub const MINI: u32 = 104;

/// Where a feed's pictures go, and with that how large they are.
#[derive(Clone, Copy, PartialEq)]
enum Goal {
    /// Small ones, for the card and the sidebar.
    Small,
    /// Large ones, for a card that fills much of the screen.
    Card,
    /// Large ones, for the open camera.
    Detail,
}

pub struct Feed {
    mac: String,
    goal: Goal,
    /// Number of the last frame. 0 asks for the current one at once.
    id: Cell<f64>,
    count: Cell<u32>,
    last: Cell<f64>,
    since: Cell<f64>,
    closed: Cell<bool>,
}

impl Feed {
    fn start(ctx: Ctx, mac: &str, goal: Goal) -> Rc<Self> {
        let feed = Rc::new(Self {
            mac: mac.to_string(),
            goal,
            id: Cell::new(0.0),
            count: Cell::new(0),
            last: Cell::new(f64::NEG_INFINITY),
            since: Cell::new(now()),
            closed: Cell::new(false),
        });
        spawn_local(feed.clone().run(ctx));
        feed
    }

    pub fn live(&self) -> bool {
        now() - self.last.get() < LIVE_FOR
    }

    async fn run(self: Rc<Self>, ctx: Ctx) {
        let request = FrameRequest::new(&self.mac, self.goal != Goal::Small);
        while !self.closed.get() {
            if document().hidden() {
                dom::shown().await;
                self.since.set(now());
                continue;
            }
            match self.step(ctx, &request).await {
                Ok(true) => {}
                Ok(false) => dom::sleep(400).await,
                Err(_) => dom::sleep(1000).await,
            }
        }
    }

    /// Fetches and draws one frame. False when there was none.
    async fn step(&self, ctx: Ctx, request: &FrameRequest) -> Result<bool, JsValue> {
        let body = request.next(self.id.get()).await?;
        if self.closed.get() {
            return Ok(true);
        }
        if body.byte_length() <= HEADER {
            return Ok(false);
        }
        let bitmap = decode(&body).await?;
        self.id.set(frame_number(&body));
        let was_live = self.live();
        self.last.set(now());
        if !self.closed.get() {
            self.draw(ctx, &bitmap);
        }
        bitmap.close();
        self.count.set(self.count.get().wrapping_add(1));
        if !was_live {
            ctx.paint_status();
        }
        Ok(true)
    }

    fn draw(&self, ctx: Ctx, bitmap: &ImageBitmap) {
        let stage = ctx.stage();
        match self.goal {
            Goal::Detail => return stage.detail.blit(bitmap, u32::MAX),
            Goal::Card => return stage.draw_card(&self.mac, bitmap),
            Goal::Small => {}
        }
        match &*ctx.place.read_untracked() {
            Place::Detail(mac) => {
                if *mac == self.mac && !stage.focus_live() && !stage.video_live(mac) {
                    stage.detail.blit(bitmap, u32::MAX);
                }
            }
            _ if stage.sharp.borrow().get(&self.mac).is_some_and(|f| f.live()) => {}
            _ => stage.draw_card(&self.mac, bitmap),
        }
        // The sidebar pictures only need to change now and then.
        if self.count.get().is_multiple_of(8)
            && let Some(row) = stage.rows.borrow().get(&self.mac)
        {
            row.blit(bitmap, MINI);
        }
    }
}

async fn decode(body: &ArrayBuffer) -> Result<ImageBitmap, JsValue> {
    let jpeg = Uint8Array::new_with_byte_offset(body, HEADER);
    let options = BlobPropertyBag::new();
    options.set_type("image/jpeg");
    let blob = Blob::new_with_u8_array_sequence_and_options(&js_sys::Array::of1(&jpeg), &options)?;
    let bitmap = window().create_image_bitmap_with_blob(&blob)?;
    JsFuture::from(bitmap).await?.dyn_into()
}

fn frame_number(body: &ArrayBuffer) -> f64 {
    let view = DataView::new(body, 0, HEADER as usize);
    let (low, high) = (view.get_uint32_endian(0, true), view.get_uint32_endian(4, true));
    f64::from(high) * 4_294_967_296.0 + f64::from(low)
}

// ---- Drawing ----

/// Something that can be drawn onto a canvas.
pub trait Picture {
    fn size(&self) -> (u32, u32);
    fn draw(&self, to: &CanvasRenderingContext2d, width: f64, height: f64) -> Result<(), JsValue>;
}

impl Picture for ImageBitmap {
    fn size(&self) -> (u32, u32) {
        (self.width(), self.height())
    }
    fn draw(&self, to: &CanvasRenderingContext2d, width: f64, height: f64) -> Result<(), JsValue> {
        to.draw_image_with_image_bitmap_and_dw_and_dh(self, 0.0, 0.0, width, height)
    }
}

impl Picture for HtmlImageElement {
    fn size(&self) -> (u32, u32) {
        (self.width(), self.height())
    }
    fn draw(&self, to: &CanvasRenderingContext2d, width: f64, height: f64) -> Result<(), JsValue> {
        to.draw_image_with_html_image_element_and_dw_and_dh(self, 0.0, 0.0, width, height)
    }
}

impl Picture for web_sys::HtmlVideoElement {
    fn size(&self) -> (u32, u32) {
        (self.video_width(), self.video_height())
    }
    fn draw(&self, to: &CanvasRenderingContext2d, width: f64, height: f64) -> Result<(), JsValue> {
        to.draw_image_with_html_video_element_and_dw_and_dh(self, 0.0, 0.0, width, height)
    }
}

impl Picture for HtmlCanvasElement {
    fn size(&self) -> (u32, u32) {
        (self.width(), self.height())
    }
    fn draw(&self, to: &CanvasRenderingContext2d, width: f64, height: f64) -> Result<(), JsValue> {
        to.draw_image_with_html_canvas_element_and_dw_and_dh(self, 0.0, 0.0, width, height)
    }
}

/// A canvas that outlives the component showing it, so that a card that comes
/// back still has its last picture. Put it in a view with `use:hosting`.
pub struct Surface {
    pub canvas: HtmlCanvasElement,
    /// Made for the first picture, because it turns an empty canvas black.
    context: OnceCell<CanvasRenderingContext2d>,
}

impl Surface {
    pub fn new() -> Rc<Self> {
        let canvas: HtmlCanvasElement = document().create_element("canvas").unwrap().unchecked_into();
        Rc::new(Self { canvas, context: OnceCell::new() })
    }

    pub fn drawn(&self) -> bool {
        self.context.get().is_some()
    }

    fn context(&self) -> &CanvasRenderingContext2d {
        self.context.get_or_init(|| {
            let options = dom::object(&[("alpha", false.into())]);
            self.canvas.get_context_with_context_options("2d", &options).unwrap().unwrap().unchecked_into()
        })
    }

    pub fn blit(&self, picture: &impl Picture, max_width: u32) {
        let (full_width, full_height) = picture.size();
        if full_width == 0 {
            return;
        }
        let width = full_width.min(max_width);
        let height = (f64::from(full_height) * f64::from(width) / f64::from(full_width)).round();
        if self.canvas.width() != width || self.canvas.height() != height as u32 {
            self.canvas.set_width(width);
            self.canvas.set_height(height as u32);
        }
        let _ = picture.draw(self.context(), f64::from(width), height);
    }
}

/// Directive: puts the canvas right after this picture, or first inside any
/// other element.
pub fn hosting(element: web_sys::Element, surface: Rc<Surface>) {
    if element.tag_name() != "IMG" {
        let _ = element.prepend_with_node_1(&surface.canvas);
        return;
    }
    // Directives run before the element has a parent to put a neighbour in.
    queue_microtask(move || {
        let _ = element.after_with_node_1(&surface.canvas);
    });
}

// ---- All of it ----

/// Every feed and canvas, by MAC address.
pub struct Stage {
    pub detail: Rc<Surface>,
    cards: RefCell<HashMap<String, Rc<Surface>>>,
    rows: RefCell<HashMap<String, Rc<Surface>>>,
    feeds: RefCell<HashMap<String, Rc<Feed>>>,
    /// Feeds with large pictures, for large cards.
    sharp: RefCell<HashMap<String, Rc<Feed>>>,
    focus: RefCell<Option<Rc<Feed>>>,
    /// The camera in the player, and when its video last arrived.
    video: RefCell<Option<(String, f64)>>,
}

impl Stage {
    pub fn new() -> Rc<Self> {
        let detail = Surface::new();
        detail.canvas.set_id("d-canvas");
        Rc::new(Self {
            detail,
            cards: RefCell::default(),
            rows: RefCell::default(),
            feeds: RefCell::default(),
            sharp: RefCell::default(),
            focus: RefCell::default(),
            video: RefCell::default(),
        })
    }

    pub fn card(&self, mac: &str) -> Rc<Surface> {
        self.cards.borrow_mut().entry(mac.to_string()).or_insert_with(Surface::new).clone()
    }

    pub fn row(&self, mac: &str) -> Rc<Surface> {
        self.rows.borrow_mut().entry(mac.to_string()).or_insert_with(Surface::new).clone()
    }

    pub fn live(&self, mac: &str) -> bool {
        self.feeds.borrow().get(mac).is_some_and(|f| f.live())
            || self.focus.borrow().as_ref().is_some_and(|f| f.mac == mac && f.live())
            || self.video_live(mac)
    }

    fn video_live(&self, mac: &str) -> bool {
        self.video.borrow().as_ref().is_some_and(|(m, at)| m == mac && now() - at < LIVE_FOR)
    }

    /// The player got video of this camera. True when that is news.
    pub fn mark_video(&self, mac: &str) -> bool {
        let known = self.video_live(mac);
        self.video.replace(Some((mac.to_string(), now())));
        !known
    }

    /// Leaves the player's last picture behind it, for while it has none.
    pub fn keep_picture(&self, mac: &str, video: &web_sys::HtmlVideoElement) {
        if self.video.borrow().as_ref().is_some_and(|(m, _)| m == mac) {
            self.detail.blit(video, u32::MAX);
        }
    }

    /// When this camera started trying to connect.
    pub fn since(&self, mac: &str) -> f64 {
        self.feeds.borrow().get(mac).map_or(0.0, |f| f.since.get())
    }

    fn focus_live(&self) -> bool {
        self.focus.borrow().as_ref().is_some_and(|f| f.live())
    }

    fn draw_card(&self, mac: &str, bitmap: &ImageBitmap) {
        if let Some(card) = self.cards.borrow().get(mac)
            && card.canvas.is_connected()
        {
            card.blit(bitmap, u32::MAX);
        }
    }

    /// Fetches large pictures for the cards of these cameras, and of no others.
    pub fn sharpen(&self, ctx: Ctx, macs: &[String]) {
        let mut sharp = self.sharp.borrow_mut();
        sharp.retain(|mac, feed| {
            let keep = macs.contains(mac);
            feed.closed.set(!keep);
            keep
        });
        for mac in macs {
            sharp.entry(mac.clone()).or_insert_with(|| Feed::start(ctx, mac, Goal::Card));
        }
    }

    /// Asks for the current picture at once instead of waiting for a new one.
    pub fn redraw(&self, mac: &str) {
        for feeds in [&self.feeds, &self.sharp] {
            if let Some(feed) = feeds.borrow().get(mac) {
                feed.id.set(0.0);
            }
        }
    }

    pub fn redraw_all(&self) {
        self.feeds.borrow().values().for_each(|f| f.id.set(0.0));
    }

    pub fn start_focus(&self, ctx: Ctx, mac: &str) {
        self.stop_focus();
        self.focus.replace(Some(Feed::start(ctx, mac, Goal::Detail)));
    }

    pub fn stop_focus(&self) {
        if let Some(feed) = self.focus.take() {
            feed.closed.set(true);
        }
    }

    /// Starts the big picture from the one the grid was showing, so it never blinks.
    pub fn hand_over(&self, mac: &str) {
        if self.feeds.borrow().get(mac).is_some_and(|f| f.live())
            && let Some(card) = self.cards.borrow().get(mac)
            && card.drawn()
        {
            self.detail.blit(&card.canvas, u32::MAX);
        }
        self.redraw(mac);
    }

    /// One feed per camera that can stream, and nothing kept for cameras that left.
    pub fn sync(&self, ctx: Ctx) {
        let snapshot = ctx.snapshot.read_untracked();
        let known: HashSet<&str> = snapshot.cameras.iter().map(|c| c.mac.as_str()).collect();
        self.cards.borrow_mut().retain(|mac, _| known.contains(mac.as_str()));
        self.rows.borrow_mut().retain(|mac, _| known.contains(mac.as_str()));
        let mut feeds = self.feeds.borrow_mut();
        feeds.retain(|mac, feed| {
            let keep = snapshot.cameras.iter().any(|c| c.mac == *mac && c.streamable);
            feed.closed.set(!keep);
            keep
        });
        for camera in snapshot.cameras.iter().filter(|c| c.streamable) {
            if !feeds.contains_key(&camera.mac) {
                feeds.insert(camera.mac.clone(), Feed::start(ctx, &camera.mac, Goal::Small));
            }
        }
    }

    /// Shows a still in the sidebar until there is video.
    pub fn mini_thumb(self: &Rc<Self>, mac: &str, url: &str) {
        let Ok(image) = HtmlImageElement::new() else {
            return;
        };
        image.set_src(url);
        let (stage, mac) = (self.clone(), mac.to_string());
        spawn_local(async move {
            if JsFuture::from(image.decode()).await.is_ok()
                && !stage.live(&mac)
                && let Some(row) = stage.rows.borrow().get(&mac)
            {
                row.blit(&image, MINI);
            }
        });
    }
}
