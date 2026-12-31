//! One device's screen: its socket (core share/server.rs `session`), the picture, the mouse, wheel and keys on it
use crate::host::{self, Recording, Sound};
use crate::input::{self, Drag, Keys};
use crate::net::{self, Ev, Socket};
use crate::picture::{Picture, Pointer, Say};
use futures::{StreamExt, channel::mpsc::UnboundedSender};
use gpui_kit::component::{ActiveTheme, Sizable, button::Button, v_flex};
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;
use x86sim_hubapi::Phone;

/// The bezel round the picture
const BEZEL: f32 = 6.0;

/// A frame drawn over the picture by the Accessibility Inspector: left, top, width, height as parts of it
#[derive(Clone)]
pub struct AxBox {
    pub at: [f32; 4],
    pub color: Hsla,
    pub label: String,
}

/// How the stream is asked for, as chosen in Sound and stream
#[derive(Clone)]
pub struct Stream {
    pub quality: String,
    /// 1: Sharp
    pub res: String,
    pub codec: String,
    pub fps: String,
}

/// An agent's touch (core acts.rs): its fingers from where to where, for how long
struct Act {
    at: Instant,
    fingers: Vec<[f32; 4]>,
    ms: u64,
}

pub struct Screen {
    /// the paired device beside another: smaller, its room given
    small: bool,
    /// this viewer may start it
    pub can_start: bool,
    pub stream: Stream,
    pub volume: f32,
    pub sound: Sound,
    pub sound_on: bool,
    pub mic_on: bool,
    recording: Option<Recording>,
    /// Tab goes to the device until the screen loses the focus
    pub send_tab: bool,
    /// the mouse drives an iPad's pointer
    pub pointer: bool,
    /// the inspector is on: the pointer picks elements, touches wait
    pub ax_live: bool,
    pub ax_boxes: Vec<AxBox>,
    pub ax_at: Option<(f32, f32, bool)>,
    acts: Vec<Act>,
    /// a two-screen phone drawn in 3D (picture.rs)
    pub view3d: bool,
    /// the link that let us in has ended
    gone: bool,
    /// what an agent did last, for a few seconds
    pub did: Option<(Instant, String)>,
    pub id: String,
    pub hello: Value,
    pub state: Value,
    pub size: (u32, u32),
    phone: Option<Phone>,
    socket: Option<Socket>,
    /// the socket's number: what an earlier one still says is dropped
    n: u64,
    raw: bool,
    asked: u32,
    picture: Picture,
    focus: FocusHandle,
    keys: Keys,
    /// hardware buttons held here
    pressed: Vec<&'static str>,
    drag: Option<Drag>,
    /// where the picture was last painted
    at: Rc<Cell<Bounds<Pixels>>>,
    /// where the stage around it begins (lib.rs)
    pub stage: Rc<Cell<Pixels>>,
    /// where its room begins
    room: Rc<Cell<Point<Pixels>>>,
    scale: Cell<f32>,
    tx: UnboundedSender<(u64, Ev)>,
}

/// Something to tell the person
pub struct Told(pub String);
impl EventEmitter<Told> for Screen {}
/// Start was pressed on a device that is off (or: get its version)
pub struct Wanted;
impl EventEmitter<Wanted> for Screen {}

impl Screen {
    pub fn new(id: String, small: bool, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(u64, Ev)>();
        let (say, mut said) = futures::channel::mpsc::unbounded::<Say>();
        cx.spawn(async move |this, cx| {
            while let Some((n, mut ev)) = rx.next().await {
                // frames that waited while the window drew: only a screen's newest is worth showing (each stands alone unencoded)
                let mut later = vec![];
                while matches!(ev, Ev::Packet(_)) && let Ok((m, next)) = rx.try_recv() {
                    if m == n && cfg!(not(target_family = "wasm")) && matches!((&ev, &next), (Ev::Packet(a), Ev::Packet(b)) if net::kind(a) == net::kind(b)) { ev = next } else { later.push((m, next)) }
                }
                if this.update(cx, |s: &mut Screen, cx| { s.take(n, ev, cx); for (m, e) in later { s.take(m, e, cx) } }).is_err() {
                    return;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            while let Some(s) = said.next().await {
                if this.update(cx, |t: &mut Screen, cx| t.said(s, cx)).is_err() {
                    return;
                }
            }
        }).detach();
        // the stream follows the room the picture has, once that has stopped changing
        cx.spawn(async move |this, cx| {
            let mut last = 0;
            loop {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let ok = this.update(cx, |s: &mut Screen, cx| {
                    let w = s.want();
                    if w != 0 && !s.gone && (s.socket.is_none() || (w != s.asked && w == last)) {
                        s.connect(w, cx);
                    }
                    last = w;
                });
                if ok.is_err() {
                    return;
                }
            }
        }).detach();
        let focus = cx.focus_handle();
        // what is held here is let go when the keys go elsewhere
        cx.on_blur(&focus, window, |s, _, cx| {
            s.keys.release().into_iter().for_each(|v| s.send(v));
            s.send_tab = false;
            cx.notify();
        }).detach();
        let text = |k: &str, d: &str| host::pref(k).as_str().unwrap_or(d).to_string();
        let stream = Stream { quality: text("quality", "1"), res: text("res", "0"), codec: text("codec", "h264"), fps: text("fps", "0") };
        Screen { small, can_start: false, stream, volume: host::pref("volume").as_f64().unwrap_or(0.8) as f32, sound: Sound::new(), sound_on: false, mic_on: false, recording: None, send_tab: false, pointer: false, ax_live: false, ax_boxes: vec![], ax_at: None, acts: vec![], view3d: false, gone: false, did: None, id, hello: Value::Null, state: Value::Null, size: (0, 0), phone: None, socket: None, n: 0, raw: true, asked: 0, picture: Picture::new(move |s| { let _ = say.unbounded_send(s); }), focus, keys: Keys::default(), pressed: vec![], drag: None, at: Rc::default(), stage: Rc::default(), room: Rc::default(), scale: Cell::new(1.0), tx }
    }

    pub fn set_phone(&mut self, p: &Phone, cx: &mut Context<Self>) {
        if self.phone.as_ref() != Some(p) {
            self.phone = Some(p.clone());
            cx.notify();
        }
    }

    pub fn running(&self) -> bool {
        self.state["running"] == true
    }

    pub fn platform(&self) -> String {
        self.hello["platform"].as_str().map(String::from).or(self.phone.as_ref().map(|p| p.platform.clone())).unwrap_or_default()
    }

    pub fn send(&self, v: Value) {
        if let Some(s) = &self.socket {
            s.send(&v);
        }
    }

    /// The stream's width for the room there is, in steps of 16. Unencoded: the picture's own pixels. Encoded: no wider
    /// than the quality allows; Sharp: twice the room (H.264 carries colour at half the size), or the device's own width
    fn want(&self) -> u32 {
        let room = (f32::from(self.at.get().size.width) * self.scale.get()).max(0.0) as u32 / 16 * 16;
        if room == 0 || self.hello["codec"] == "raw" || cfg!(not(target_family = "wasm")) && self.stream.codec == "h264" {
            return room;
        }
        if self.stream.res == "1" {
            return self.own_width().map_or(room * 2, |own| own.div_ceil(16) * 16).min(room * 2);
        }
        room.min(match self.stream.quality.as_str() { "0" => 544, "2" => 1408, _ => 896 })
    }

    /// The device's pixels across, as it is held now
    fn own_width(&self) -> Option<u32> {
        let [a, b] = self.phone.as_ref()?.screen[..] else { return None };
        Some(if self.size.0 > self.size.1 || a > b { a.max(b) } else { a.min(b) } as u32)
    }

    fn connect(&mut self, w: u32, _: &mut Context<Self>) {
        self.n += 1;
        self.asked = w;
        self.picture.reset();
        let tx = (self.n, self.tx.clone());
        // (the desktop app decodes no video)
        let mut more = if cfg!(not(target_family = "wasm")) && self.stream.codec == "h264" { "&raw=only" } else if self.raw && self.stream.codec == "h264" { "&raw=1" } else { "" }.to_string();
        if !self.small && self.picture.can_3d() {
            more += &format!("&duo=1&w2={}", (w * 6 / 10).clamp(160, 2048) / 16 * 16);
        }
        // (a hub that encodes on a GPU sends the device's own width instead, to a browser near it)
        if cfg!(target_family = "wasm") && self.stream.res != "1" && !self.view3d && host::near() && let Some(own) = self.own_width() {
            more += &format!("&own={own}");
        }
        self.socket = Socket::open(&format!("/ws/{}?codec={}&w={}&q={}&fps={}{}", net::enc(&self.id), self.stream.codec, w.clamp(160, 2048), self.stream.quality, self.stream.fps, more), tx);
    }

    fn take(&mut self, n: u64, ev: Ev, cx: &mut Context<Self>) {
        if n != self.n {
            return;
        }
        match ev {
            Ev::Packet(p) if matches!(net::kind(&p), 3 | 4) => {
                if self.sound_on {
                    self.sound.packet(net::kind(&p), &net::payload(&p), self.volume);
                }
            }
            Ev::Packet(p) => {
                self.picture.packet(p, cx);
                #[cfg(not(target_family = "wasm"))]
                cx.notify();
            }
            Ev::Closed => {
                self.socket = None;
                self.state = Value::Null;
                cx.notify();
            }
            Ev::Text(v) => {
                match v["t"].as_str().unwrap_or("") {
                    "hello" => {
                        self.hello = v;
                        self.view3d = self.hello["model3d"] == true && !self.small && self.picture.can_3d();
                        if self.view3d {
                            self.picture.start_3d(self.can_start);
                        }
                        if self.sound_on {
                            self.send(json!({"t": "audio", "on": true, "codec": Sound::codec()}));
                        }
                    }
                    "act" => match v["did"].as_str() {
                        Some(d) => self.did = Some((Instant::now(), d.into())),
                        None => {
                            let f = v["fingers"].as_array().into_iter().flatten().map(|f| std::array::from_fn(|i| f[i].as_f64().unwrap_or(0.0) as f32)).collect();
                            self.acts.push(Act { at: Instant::now(), fingers: f, ms: v["ms"].as_u64().unwrap_or(0).min(5000) });
                        }
                    },
                    "expired" | "revoked" => {
                        self.gone = true;
                        self.socket = None;
                    }
                    "state" => {
                        let was = self.running();
                        self.state = v;
                        self.picture.state(&self.state);
                        if self.running() && !was {
                            self.send(json!({"t": "key-frame"}));
                        }
                    }
                    "slow" => self.said(Say::Slow, cx),
                    "error" => cx.emit(Told(v["error"].as_str().unwrap_or("").into())),
                    _ => return,
                }
                cx.notify();
            }
        }
    }

    fn said(&mut self, s: Say, cx: &mut Context<Self>) {
        match s {
            Say::Size(w, h) => {
                self.size = (w, h);
                cx.notify();
            }
            Say::Send(v) => self.send(v),
            Say::Flat => {
                self.view3d = false;
                self.connect(self.asked, cx);
            }
            #[cfg(not(target_family = "wasm"))]
            Say::Model(_) | Say::Drawn(_) | Say::Again => {
                if self.picture.heard(s, cx) {
                    self.said(Say::Flat, cx);
                }
                cx.notify();
            }
            // (the desktop app takes no other stream)
            Say::Slow if cfg!(not(target_family = "wasm")) => {}
            Say::Slow => {
                self.raw = false;
                self.connect(self.asked, cx);
            }
        }
    }

    /// Where the picture goes in `room`: the device's shape, as large as fits
    fn fit(&self, room: Bounds<Pixels>) -> Bounds<Pixels> {
        let own = self.phone.as_ref().filter(|p| p.screen.len() == 2 && p.screen[0] > 0.0).map(|p| (p.screen[0] as f32, p.screen[1] as f32)).unwrap_or((390.0, 844.0));
        let (w, h) = match self.size {
            (0, _) | (_, 0) => own,
            // the picture's turn, the device's exact shape
            (w, h) if (w > h) != (own.0 > own.1) => (own.1, own.0),
            (w, h) if ((w as f32 / h as f32) / (own.0 / own.1) - 1.0).abs() < 0.02 => own,
            (w, h) => (w as f32, h as f32),
        };
        let m = 2.0 * (BEZEL + if self.small { 0.0 } else { 18.0 });
        let k = ((f32::from(room.size.width) - m) / w).min((f32::from(room.size.height) - m) / h).max(0.02);
        let s = size(px(w * k), px(h * k));
        Bounds::new(point(room.origin.x + (room.size.width - s.width) / 2., room.origin.y + (room.size.height - s.height) / 2.), s)
    }

    /// A place in the window as a part of the picture (0..1), and whether it is on it
    fn norm(&self, p: Point<Pixels>) -> ((f32, f32), bool) {
        let b = self.at.get();
        if b.size.width <= px(0.) {
            return ((0.0, 0.0), false);
        }
        ((((p.x - b.origin.x) / b.size.width).clamp(0.0, 1.0), ((p.y - b.origin.y) / b.size.height).clamp(0.0, 1.0)), b.contains(&p))
    }

    fn mouse(&self) -> bool {
        self.hello["mouse"] == true
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (p, on) = self.norm(e.position);
        if self.ax_live {
            self.ax_at = on.then_some((p.0, p.1, true));
            return cx.notify();
        }
        if !on || !self.running() {
            return;
        }
        window.focus(&self.focus, cx);
        if self.view3d {
            return self.act(Pointer::Down(self.place(e.position), e.button, e.modifiers), cx);
        }
        if self.mouse() {
            let b = match e.button { MouseButton::Left => 1, MouseButton::Right => 2, _ => 4 };
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": b}));
            return;
        }
        if e.button != MouseButton::Left {
            return;
        }
        let d = match self.platform().as_str() {
            "tvos" => Drag::Select,
            "xros" => Drag::Gaze,
            _ if self.pointer => Drag::Gaze,
            _ if e.modifiers.alt => Drag::Pinch(p),
            _ if e.modifiers.shift => Drag::Pan,
            _ => Drag::One,
        };
        self.drag = Some(d);
        d.say("down", p).into_iter().for_each(|v| self.send(v));
    }

    fn moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (p, on) = self.norm(e.position);
        if self.ax_live {
            if on {
                self.ax_at = Some((p.0, p.1, false));
                cx.notify();
            }
            return;
        }
        if self.view3d {
            // (a button let go outside the window is over here)
            let p = self.place(e.position);
            return self.act(if e.pressed_button.is_some() { Pointer::Move(p) } else { Pointer::Up(p) }, cx);
        }
        if self.mouse() && self.running() {
            let b = match e.pressed_button { Some(MouseButton::Left) => 1, Some(MouseButton::Right) => 2, Some(_) => 4, None => 0 };
            if on || b != 0 {
                self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": b}));
            }
        } else if let Some(d) = self.drag {
            d.say("move", p).into_iter().for_each(|v| self.send(v));
        } else if on && self.running() && (self.pointer || self.platform() == "xros") {
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1}));
        }
    }

    fn up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.view3d {
            return self.act(Pointer::Up(self.place(e.position)), cx);
        }
        let (p, on) = self.norm(e.position);
        if let Some(d) = self.drag.take() {
            d.say("up", p).into_iter().for_each(|v| self.send(v));
        } else if self.mouse() && on {
            self.send(json!({"t": "pointer", "a": "at", "x": p.0, "y": p.1, "b": 0}));
        }
    }

    /// A place in the window, from the picture's corner
    fn place(&self, p: Point<Pixels>) -> [f32; 2] {
        let o = self.at.get().origin;
        [(p.x - o.x).into(), (p.y - o.y).into()]
    }

    /// The pointer on the 3D phone
    fn act(&mut self, a: Pointer, cx: &mut Context<Self>) {
        self.picture.act(a).into_iter().for_each(|v| self.send(v));
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let (p, on) = self.norm(e.position);
        if !on || self.ax_live || !self.running() || matches!(self.drag, Some(Drag::One | Drag::Pinch(_) | Drag::Pan)) {
            return;
        }
        if self.view3d {
            let by = match e.delta { ScrollDelta::Pixels(d) => [-f32::from(d.x), -f32::from(d.y)], ScrollDelta::Lines(d) => [-d.x * 40. / 3., -d.y * 40. / 3.] };
            self.act(Pointer::Wheel(self.place(e.position), by, e.modifiers.alt || e.modifiers.control), cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let _ = this.update(cx, |s, cx| s.act(Pointer::Rest, cx));
            })
            .detach();
            return;
        }
        // GPUI's deltas move the content; the hub takes the browser's, which move the view
        let (m, dx, dy) = match e.delta {
            ScrollDelta::Pixels(d) => (0, -f32::from(d.x), -f32::from(d.y)),
            ScrollDelta::Lines(d) => (1, -d.x / 3.0, -d.y / 3.0),
        };
        let b = self.at.get().size;
        self.send(json!({"t": "wheel", "m": m, "dx": dx, "dy": dy, "x": p.0, "y": p.1, "w": f32::from(b.width), "h": f32::from(b.height)}));
    }

    fn key(&mut self, k: &Keystroke, down: bool, cx: &mut Context<Self>) {
        if !self.running() || (k.key == "tab" && !self.send_tab) || (self.send_tab && k.key == "f6") {
            return;
        }
        cx.stop_propagation();
        if down && (k.modifiers.control || k.modifiers.platform) && k.key == "v" && !k.modifiers.shift {
            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.type_text(&t);
            }
            return;
        }
        if let Some(b) = input::button(&k.key, self.platform() == "tvos") {
            self.send(json!({"t": "button", "n": b, "d": down}));
            return;
        }
        for v in self.keys.sync(&k.modifiers) {
            self.send(v);
        }
        if let Some(v) = input::usage(&k.key).and_then(|u| self.keys.set(u, down)) {
            self.send(v);
        }
    }

    /// A hardware button goes down or up; only one held here is let go (a release anywhere in the window is heard)
    pub fn press(&mut self, name: &'static str, down: bool) {
        if self.pressed.contains(&name) == down {
            return;
        }
        if down { self.pressed.push(name) } else { self.pressed.retain(|n| *n != name) }
        self.send(json!({"t": "button", "n": name, "d": down}));
    }

    /// Folds a two-screen phone to `deg`
    pub fn hinge(&self, deg: f32) {
        self.send(json!({"t": "hinge", "deg": deg, "ms": 40}));
        self.picture.hinge(deg);
    }

    pub fn pose(&self, key: &str, deg: f32, orientation: &str) {
        self.send(json!({"t": "hinge", "pose": key}));
        self.picture.pose(deg, orientation);
    }

    pub fn reset_view(&self) {
        self.picture.reset_view();
    }

    /// A key held by a button on screen (the remote's clickpad)
    pub fn press_key(&mut self, usage: u32, down: bool) {
        if let Some(v) = self.keys.set(usage, down) {
            self.send(v);
        }
    }

    // ---- this viewer's own: sound, microphone, recording, the stream

    pub fn frames(&self) -> u32 {
        self.picture.count()
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v;
        host::set_pref("volume", v.into());
    }

    pub fn toggle_sound(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.sound_on;
        self.sound_on = self.sound.play(on);
        self.send(json!({"t": "audio", "on": self.sound_on, "codec": Sound::codec()}));
        if on && !self.sound_on {
            crate::ui::failed("Nothing to play sound with (pw-cat or pacat)", window, cx);
        }
        cx.notify();
    }

    pub fn toggle_mic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (on, say) = (!self.mic_on, self.socket.as_ref().map(Socket::say));
        self.mic_on = self.sound.record(on, move |b| if let Some(s) = &say { s.mic(b) });
        if !self.mic_on {
            self.send(json!({"t": "mic", "on": false}));
            if on {
                crate::ui::failed("No microphone", window, cx);
            }
        }
        cx.notify();
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn toggle_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.recording.take() {
            let said = r.stop(&self.picture);
            if !said.is_empty() {
                crate::ui::toast(said, window, cx);
            }
        } else {
            let name = self.phone.as_ref().map(|p| p.name.clone()).unwrap_or_default();
            match Recording::start(&self.id, host::file_name("video", &name, host::VIDEO), &self.picture) {
                Ok(r) => self.recording = Some(r),
                Err(e) => crate::ui::failed(e, window, cx),
            }
        }
        cx.notify();
    }

    pub fn set_stream(&mut self, what: &str, v: &str, cx: &mut Context<Self>) {
        match what { "quality" => self.stream.quality = v.into(), "res" => self.stream.res = v.into(), "codec" => self.stream.codec = v.into(), _ => self.stream.fps = v.into() }
        host::set_pref(what, v.into());
        self.connect(self.want(), cx);
        cx.notify();
    }

    pub fn set_pointer(&mut self, on: bool, cx: &mut Context<Self>) {
        self.pointer = on;
        if !on {
            self.send(json!({"t": "pointer", "a": "remove"}));
        }
        cx.notify();
    }

    pub fn set_send_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_tab = !self.send_tab;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn type_text(&mut self, s: &str) {
        self.keys.release().into_iter().for_each(|v| self.send(v));
        self.send(json!({"t": "text", "s": s}));
    }

    /// Where the picture with its bezel ends, from the stage's left
    pub fn edge(&self) -> Pixels {
        if self.view3d { self.at.get().right() - self.stage.get() - px(12.) } else { self.at.get().right() - self.stage.get() + px(BEZEL) }
    }

    /// How large the picture is: window pixels a point of the device
    pub fn scale_of(&self) -> Option<f32> {
        let pt = &self.phone.as_ref()?.pt;
        let b = self.at.get().size;
        let long = f32::from(b.width).max(f32::from(b.height));
        (pt.len() == 2 && long > 0.0).then(|| long / (pt[0].max(pt[1]) as f32))
    }

    /// The agents' touches of the moment: rings where their fingers are (true: another frame is wanted)
    fn paint_acts(&self, at: Bounds<Pixels>, color: Hsla, window: &mut Window) -> bool {
        for a in &self.acts {
            let t = a.at.elapsed().as_millis() as f32;
            let (go, fade) = ((t / a.ms.max(1) as f32).min(1.0), 1.0 - ((t - a.ms as f32) / 500.0).clamp(0.0, 1.0));
            for [x1, y1, x2, y2] in &a.fingers {
                let c = point(at.origin.x + at.size.width * (x1 + (x2 - x1) * go), at.origin.y + at.size.height * (y1 + (y2 - y1) * go));
                let r = px(14. + 8. * (1.0 - fade));
                window.paint_quad(quad(Bounds::centered_at(c, size(r * 2., r * 2.)), Corners::all(r), color.opacity(0.25 * fade), Edges::all(px(2.)), color.opacity(fade), BorderStyle::Solid));
            }
        }
        !self.acts.is_empty()
    }

    /// What lies over the picture while there is nothing to see
    fn word(&self) -> Option<&'static str> {
        let state = self.phone.as_ref().map(|p| p.state.as_str()).unwrap_or("");
        if self.gone {
            return Some("This link has expired");
        }
        match (self.running(), state) {
            (true, _) if self.size.0 > 0 => None,
            (_, "starting" | "running") => Some("Starting"),
            (_, "stopping") => Some("Stopping"),
            (_, "off" | "failed") => Some("Off"),
            _ => Some("Connecting"),
        }
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale.set(window.scale_factor());
        self.acts.retain(|a| a.at.elapsed().as_millis() < a.ms as u128 + 500);
        // fingers on a browser's glass wait while the inspector picks or a dialog is open
        let live = self.running() && !self.ax_live && !gpui_kit::component::WindowExt::has_active_dialog(window, cx);
        let (this, ground, ring) = (cx.entity(), cx.theme().muted, cx.theme().primary);
        let corner = self.hello["corner"].as_f64().or(self.phone.as_ref().and_then(|p| p.corner)).unwrap_or(0.0) as f32;
        let long = matches!(self.platform().as_str(), "tvos" | "xros");
        let word = self.word();
        let dim = word.is_some();
        let start = self.phone.as_ref().filter(|p| word == Some("Off") && self.can_start && p.fetch.is_none()).map(|p| if p.installed { ("play", "Start".to_string()) } else { ("download", format!("Get {}", p.os)) });
        div()
            .id("screen")
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(|s, e, w, cx| s.down(e, w, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|s, e, w, cx| s.down(e, w, cx)))
            .on_mouse_move(cx.listener(|s, e, _, cx| s.moved(e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|s, e, _, cx| s.up(e, cx)))
            .on_mouse_up(MouseButton::Right, cx.listener(|s, e, _, cx| s.up(e, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|s, e, _, cx| s.up(e, cx)))
            .on_mouse_up_out(MouseButton::Right, cx.listener(|s, e, _, cx| s.up(e, cx)))
            .on_scroll(cx.listener(|s, e, _, cx| s.wheel(e, cx)))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| if !e.is_held { s.key(&e.keystroke, true, cx) } else { cx.stop_propagation() }))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, cx| s.key(&e.keystroke, false, cx)))
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| if s.running() { for v in s.keys.sync(&e.modifiers) { s.send(v) } }))
            .child(
                canvas(|_, _, _| (), move |room, _, window, cx| {
                    let s = this.read(cx);
                    let at = if s.view3d { room } else { s.fit(room) };
                    if s.at.replace(at) != at {
                        // what stands beside the picture follows it
                        let t = this.clone();
                        window.on_next_frame(move |_, cx| t.update(cx, |_, cx| cx.notify()));
                    }
                    s.room.set(room.origin);
                    let side = if long { at.size.width.max(at.size.height) } else { at.size.width.min(at.size.height) };
                    let r = (side * corner).max(px(2.));
                    if !s.small {
                        s.picture.ground(room, ground, window);
                    }
                    let b = px(BEZEL);
                    if s.view3d { s.picture.place_3d(at, live, window) } else { s.picture.paint(at, r, live, window) }
                    if !s.view3d { window.paint_quad(quad(at.dilate(b), Corners::all(r + b), transparent_black(), Edges::all(b), rgb(0x18181b), BorderStyle::Solid)) }
                    if dim && !s.view3d {
                        window.paint_quad(quad(at, Corners::all(r), black().opacity(0.55), Edges::default(), transparent_black(), BorderStyle::Solid));
                    }
                    for x in &s.ax_boxes {
                        let [l, t, w, h] = x.at;
                        let o = point(at.origin.x + at.size.width * l, at.origin.y + at.size.height * t);
                        window.paint_quad(quad(Bounds::new(o, size(at.size.width * w, at.size.height * h)), Corners::all(px(3.)), x.color.opacity(0.12), Edges::all(px(1.5)), x.color, BorderStyle::Solid));
                    }
                    if s.paint_acts(at, ring, window) {
                        window.request_animation_frame();
                    }
                })
                .size_full(),
            )
            .children(self.ax_boxes.iter().filter(|b| !b.label.is_empty()).map(|b| {
                let (at, room) = (self.at.get(), self.room.get());
                div().absolute().left(at.origin.x - room.x + at.size.width * b.at[0]).top((at.origin.y - room.y + at.size.height * b.at[1] - px(18.)).max(px(0.))).px_1().rounded_sm().bg(b.color).text_color(gpui_kit::white()).text_size(px(10.)).whitespace_nowrap().child(b.label.clone())
            }))
            .when_some(word, |d, w| {
                let (at, room) = (self.at.get(), self.room.get());
                d.child(v_flex().absolute().left(at.origin.x - room.x).top(at.origin.y - room.y).w(at.size.width).h(at.size.height).items_center().justify_center().gap_3().text_sm().text_color(white()).child(w)
                    .children(start.map(|(i, l)| Button::new("start-here").small().icon(crate::assets::icon(i)).map(|b| if self.small { b.tooltip(l) } else { b.label(l) }).on_click(cx.listener(|_, _, _, cx| cx.emit(Wanted))))))
            })
    }
}
