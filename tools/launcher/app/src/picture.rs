//! The device's picture. On the desktop each frame is an image in the window; in the browser a canvas of its own lies
//! under the app's (js/video.js), which leaves the place clear, so a frame never passes through the app.
use crate::net::Packet;
use gpui_kit::*;

/// What a picture says to its screen
pub enum Say {
    /// the first picture, or one of another size
    Size(u32, u32),
    /// a message for the device's socket: a finger, a wish for a key frame (the browser's)
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    Send(serde_json::Value),
    /// unencoded frames don't get through in time
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    Slow,
    /// the 3D view can't be drawn: the phone is shown flat
    Flat,
    /// the desktop's 3D phone: its model is there (or isn't), a picture of it is drawn, it wants another one
    #[cfg(not(target_family = "wasm"))]
    Model(Option<Box<crate::duo3d::Model>>),
    #[cfg(not(target_family = "wasm"))]
    Drawn(Option<crate::duo3d::Pic>),
    #[cfg(not(target_family = "wasm"))]
    Again,
}

/// What the pointer does to the 3D phone, in its room's pixels
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub enum Pointer {
    Down([f32; 2], MouseButton, Modifiers),
    Move([f32; 2]),
    Up([f32; 2]),
    /// where, how far, whether it zooms
    Wheel([f32; 2], [f32; 2], bool),
    /// the wheel has rested
    Rest,
}

pub use imp::Picture;

#[cfg(not(target_family = "wasm"))]
mod imp {
    use super::*;
    use crate::duo3d::{Duo, Model, Pic};
    use crate::net::{HEAD, Head};
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    pub struct Picture {
        now: Option<Arc<RenderImage>>,
        size: (u32, u32),
        n: u32,
        say: Arc<dyn Fn(Say) + Send + Sync>,
        // a two-screen phone in 3D: asked for (may it be touched), its view, and what waits for that
        asked: Cell<Option<bool>>,
        duo: RefCell<Option<Duo>>,
        flat: bool,
        state: RefCell<serde_json::Value>,
        pics: [Option<Pic>; 2],
        color: Cell<Hsla>,
    }

    impl Picture {
        pub fn new(say: impl Fn(Say) + Send + Sync + 'static) -> Picture {
            Picture { now: None, size: (0, 0), n: 0, say: Arc::new(say), asked: Cell::new(None), duo: RefCell::new(None), flat: false, state: RefCell::default(), pics: [None, None], color: Cell::default() }
        }
        pub fn packet(&mut self, mut p: Packet, cx: &mut App) {
            // (the outer screen's beside the inner one: core share/video.rs OUTER)
            let Some(h) = Head::of(&p).filter(|h| h.kind & 15 == 6) else { return };
            p.drain(..HEAD);
            self.n += 1;
            let outer = h.kind >> 4 == 1;
            if self.asked.get().is_none() {
                self.show((h.w, h.h, p), cx);
            } else if let Some(d) = self.duo.get_mut() {
                d.picture(outer as usize, (h.w, h.h, p));
            } else {
                self.pics[outer as usize] = Some((h.w, h.h, p));
            }
            if self.size != (h.w, h.h) && (!outer || self.size == (0, 0)) {
                self.size = (h.w, h.h);
                (self.say)(Say::Size(h.w, h.h));
            }
        }
        fn show(&mut self, (w, h, px): Pic, cx: &mut App) {
            let Some(px) = image::RgbaImage::from_raw(w, h, px) else { return };
            let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(px)]));
            if let Some(old) = self.now.replace(new) {
                cx.drop_image(old, None);
            }
        }
        pub fn paint(&self, at: Bounds<Pixels>, radius: Pixels, _live: bool, window: &mut Window) {
            match &self.now {
                Some(i) => { let _ = window.paint_image(at, at, Corners::all(radius), i.clone(), 0, false); }
                // (3D or not, a screen without a picture is dark)
                None if self.asked.get().is_none() => window.paint_quad(quad(at, Corners::all(radius), black(), Edges::default(), transparent_black(), BorderStyle::Solid)),
                None => {}
            }
        }
        /// the ground round the picture
        pub fn ground(&self, at: Bounds<Pixels>, color: Hsla, window: &mut Window) {
            self.color.set(color);
            window.paint_quad(fill(at, color));
        }
        pub fn reset(&mut self) {
            self.size = (0, 0);
        }
        /// frames shown so far
        pub fn count(&self) -> u32 {
            self.n
        }
        // ---- the 3D phone (duo3d.rs)
        pub fn can_3d(&self) -> bool {
            !self.flat
        }
        pub fn start_3d(&self, control: bool) {
            if self.asked.replace(Some(control)).is_none() {
                let say = self.say.clone();
                std::thread::spawn(move || say(Say::Model(crate::net::bytes("/devicemodel/duo").ok().and_then(|b| Model::parse(&b)).map(Box::new))));
            }
        }
        pub fn place_3d(&self, at: Bounds<Pixels>, _live: bool, window: &mut Window) {
            if let Some(d) = self.duo.borrow_mut().as_mut() {
                self.paint(at, px(0.), true, window);
                let c = self.color.get().to_rgb();
                d.draw([at.size.width.into(), at.size.height.into()], window.scale_factor(), [c.r, c.g, c.b]);
            }
        }
        /// News of the 3D phone; true: it can't be drawn
        pub fn heard(&mut self, s: Say, cx: &mut App) -> bool {
            match s {
                Say::Model(Some(m)) => {
                    let say = self.say.clone();
                    let mut d = Duo::new(*m, self.asked.get() == Some(true), move |p| say(Say::Drawn(p)));
                    d.state(&self.state.borrow());
                    for (i, p) in std::mem::take(&mut self.pics).into_iter().enumerate() {
                        if let Some(p) = p {
                            d.picture(i, p);
                        }
                    }
                    self.now = None;
                    self.duo.replace(Some(d));
                }
                Say::Drawn(Some(p)) => {
                    self.show(p, cx);
                    if let Some(d) = self.duo.get_mut() {
                        d.drawn();
                    }
                }
                Say::Model(None) | Say::Drawn(None) => {
                    (self.flat, self.now) = (true, None);
                    self.asked.set(None);
                    self.duo.replace(None);
                    return true;
                }
                _ => {}
            }
            false
        }
        /// The pointer on it: what the device hears
        pub fn act(&self, a: Pointer) -> Vec<serde_json::Value> {
            let mut d = self.duo.borrow_mut();
            let Some(d) = d.as_mut() else { return vec![] };
            match a {
                Pointer::Down(p, b, m) => d.down(p, b, m).into_iter().collect(),
                Pointer::Move(p) => d.moved(p).into_iter().collect(),
                Pointer::Up(p) => d.up(p).into_iter().collect(),
                Pointer::Wheel(p, by, zoom) => d.wheel(p, by, zoom),
                Pointer::Rest => d.wheel_rests().into_iter().collect(),
            }
        }
        fn tell(&self, f: impl FnOnce(&mut Duo)) {
            if let Some(d) = self.duo.borrow_mut().as_mut() {
                f(d);
                (self.say)(Say::Again);
            }
        }
        pub fn state(&self, v: &serde_json::Value) {
            self.state.replace(v.clone());
            self.tell(|d| d.state(v));
        }
        pub fn hinge(&self, deg: f32) {
            self.tell(|d| d.command(deg));
        }
        pub fn pose(&self, deg: f32, orientation: &str) {
            self.tell(|d| d.pose(deg, orientation));
        }
        pub fn reset_view(&self) {
            self.tell(Duo::reset_view);
        }
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use super::*;
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/js/video.js")]
    extern "C" {
        type Video;
        #[wasm_bindgen(constructor)]
        fn new(size: &Closure<dyn Fn(u32, u32)>, say: &Closure<dyn Fn(String)>, touch: &Closure<dyn Fn(String)>) -> Video;
        #[wasm_bindgen(method)]
        fn place(this: &Video, x: f32, y: f32, w: f32, h: f32, r: f32, live: bool);
        #[wasm_bindgen(method)]
        fn ground(this: &Video, css: &str);
        #[wasm_bindgen(method)]
        fn packet(this: &Video, b: &js_sys::ArrayBuffer);
        #[wasm_bindgen(method)]
        fn reset(this: &Video);
        #[wasm_bindgen(method)]
        fn close(this: &Video);
        #[wasm_bindgen(method)]
        fn record(this: &Video, on: bool, name: &str) -> bool;
        #[wasm_bindgen(method, getter)]
        fn n(this: &Video) -> u32;
        #[wasm_bindgen(method, getter, js_name = can3d)]
        fn can_3d(this: &Video) -> bool;
        #[wasm_bindgen(method, js_name = start3d)]
        fn start_3d(this: &Video, control: bool) -> js_sys::Promise;
        #[wasm_bindgen(method, js_name = place3d)]
        fn place_3d(this: &Video, x: f32, y: f32, w: f32, h: f32, live: bool);
        #[wasm_bindgen(method)]
        fn state(this: &Video, json: &str);
        #[wasm_bindgen(method)]
        fn hinge(this: &Video, deg: f32);
        #[wasm_bindgen(method)]
        fn pose(this: &Video, deg: f32, orientation: &str);
        #[wasm_bindgen(method, js_name = resetView)]
        fn reset_view(this: &Video);
    }

    pub struct Picture {
        video: Video,
        _keep: (Closure<dyn Fn(u32, u32)>, Closure<dyn Fn(String)>, Closure<dyn Fn(String)>),
    }

    impl Picture {
        pub fn new(say: impl Fn(Say) + 'static) -> Picture {
            let say = Rc::new(say);
            let (a, b, c) = (say.clone(), say.clone(), say);
            let size = Closure::<dyn Fn(u32, u32)>::new(move |w, h| a(Say::Size(w, h)));
            let word = Closure::<dyn Fn(String)>::new(move |s: String| b(if s == "slow" { Say::Slow } else if s == "flat" { Say::Flat } else { Say::Send(serde_json::json!({"t": s})) }));
            let touch = Closure::<dyn Fn(String)>::new(move |s: String| {
                if let Ok(v) = serde_json::from_str(&s) {
                    c(Say::Send(v));
                }
            });
            Picture { video: Video::new(&size, &word, &touch), _keep: (size, word, touch) }
        }
        pub fn packet(&mut self, p: Packet, _: &mut App) {
            self.video.packet(&p);
        }
        pub fn paint(&self, at: Bounds<Pixels>, radius: Pixels, live: bool, _: &mut Window) {
            self.video.place(at.origin.x.into(), at.origin.y.into(), at.size.width.into(), at.size.height.into(), radius.into(), live);
        }
        pub fn ground(&self, _: Bounds<Pixels>, color: Hsla, _: &mut Window) {
            self.video.ground(&format!("hsl({} {}% {}%)", color.h * 360.0, color.s * 100.0, color.l * 100.0));
        }
        pub fn reset(&mut self) {
            self.video.reset();
        }
        pub fn count(&self) -> u32 {
            self.video.n()
        }
        pub fn can_3d(&self) -> bool {
            self.video.can_3d()
        }
        pub fn start_3d(&self, control: bool) {
            let _ = self.video.start_3d(control);
        }
        pub fn place_3d(&self, at: Bounds<Pixels>, live: bool, _: &mut Window) {
            self.video.place_3d(at.origin.x.into(), at.origin.y.into(), at.size.width.into(), at.size.height.into(), live);
        }
        // (video.js hears the pointer itself)
        pub fn act(&self, _: Pointer) -> Vec<serde_json::Value> {
            vec![]
        }
        pub fn state(&self, v: &serde_json::Value) {
            self.video.state(&v.to_string());
        }
        pub fn hinge(&self, deg: f32) {
            self.video.hinge(deg);
        }
        pub fn pose(&self, deg: f32, orientation: &str) {
            self.video.pose(deg, orientation);
        }
        pub fn reset_view(&self) {
            self.video.reset_view();
        }
        pub fn record(&self, on: bool, name: &str) -> bool {
            self.video.record(on, name)
        }
    }

    impl Drop for Picture {
        fn drop(&mut self) {
            self.video.close();
        }
    }
}
