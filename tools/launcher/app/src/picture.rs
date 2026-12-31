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
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    Flat,
}

pub use imp::Picture;

#[cfg(not(target_family = "wasm"))]
mod imp {
    use super::*;
    use crate::net::{HEAD, Head};
    use std::sync::Arc;

    pub struct Picture {
        now: Option<Arc<RenderImage>>,
        size: (u32, u32),
        n: u32,
        say: Box<dyn Fn(Say)>,
    }

    impl Picture {
        pub fn new(say: impl Fn(Say) + 'static) -> Picture {
            Picture { now: None, size: (0, 0), n: 0, say: Box::new(say) }
        }
        pub fn packet(&mut self, mut p: Packet, cx: &mut App) {
            let Some(h) = Head::of(&p).filter(|h| h.kind == 6) else { return };
            p.drain(..HEAD);
            let Some(px) = image::RgbaImage::from_raw(h.w, h.h, p) else { return };
            let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(px)]));
            if let Some(old) = self.now.replace(new) {
                cx.drop_image(old, None);
            }
            self.n += 1;
            if self.size != (h.w, h.h) {
                self.size = (h.w, h.h);
                (self.say)(Say::Size(h.w, h.h));
            }
        }
        pub fn paint(&self, at: Bounds<Pixels>, radius: Pixels, _live: bool, window: &mut Window) {
            if let Some(i) = &self.now {
                let _ = window.paint_image(at, at, Corners::all(radius), i.clone(), 0, false);
            }
        }
        /// the ground round the picture
        pub fn ground(&self, at: Bounds<Pixels>, color: Hsla, window: &mut Window) {
            window.paint_quad(fill(at, color));
        }
        pub fn reset(&mut self) {
            self.size = (0, 0);
        }
        /// frames shown so far
        pub fn count(&self) -> u32 {
            self.n
        }
        // a two-screen phone in 3D is the browser's (js/video.js); here it is flat
        pub fn can_3d(&self) -> bool {
            false
        }
        pub fn start_3d(&self, _control: bool) {}
        pub fn place_3d(&self, _at: Bounds<Pixels>, _live: bool) {}
        pub fn state(&self, _: &serde_json::Value) {}
        pub fn hinge(&self, _: f32) {}
        pub fn pose(&self, _: f32, _: &str) {}
        pub fn reset_view(&self) {}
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
        pub fn place_3d(&self, at: Bounds<Pixels>, live: bool) {
            self.video.place_3d(at.origin.x.into(), at.origin.y.into(), at.size.width.into(), at.size.height.into(), live);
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
