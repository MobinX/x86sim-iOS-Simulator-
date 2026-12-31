//! The iPhone Duo in 3D on the desktop (the browser's: ../web/js/duo3d.js, the same model, camera and gestures): Apple's
//! own model from the hub (/devicemodel/duo: Xcode's, from the person's own Xcode.xip; core devicemodel.rs), folded about
//! its hinge, its two screens the phone's live pictures. gpu.rs draws it on a thread of its own.
//!
//! A drag with the right button (or Alt, or anywhere off the screens) turns the view, the wheel with Alt (or off the
//! screens) zooms, a double right click resets. Everything else is a touch on the screen under the pointer.
mod gpu;

use gpui_kit::{MouseButton, Modifiers};
use serde_json::{Value, json};
use std::f32::consts::PI;
use std::sync::{Arc, mpsc};
use std::time::Instant;

/// Sizes in the inner screen's pixels, the model's space
const INNER: [f32; 2] = [2853., 2007.];
const OUTER: [f32; 2] = [1398., 2034.];
const BEZEL: f32 = 46.;
/// At most this many degrees a second; how fast the hinge closes on its target, how fast the camera settles (per second)
const SPEED: f32 = 300.;
const HINGE_RATE: f32 = 14.;
const SETTLE: f32 = 7.;

type V3 = [f32; 3];

fn rot_x(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
}
fn rot_y(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    [p[0] * c - p[2] * s, p[1], p[0] * s + p[2] * c]
}
fn rot_z(p: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]]
}
fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(2. * PI) - PI
}

/// A texture of a material: its image, uv set and channel, a normal map's scale and bias
#[derive(serde::Deserialize)]
pub struct Tex {
    image: usize,
    uv: u32,
    channel: u32,
    scale: [f32; 4],
    bias: [f32; 4],
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mat {
    base: V3,
    base_tex: Option<Tex>,
    metallic: f32,
    metallic_tex: Option<Tex>,
    roughness: f32,
    roughness_tex: Option<Tex>,
    occlusion_tex: Option<Tex>,
    normal_tex: Option<Tex>,
    opacity: f32,
    opacity_tex: Option<Tex>,
    clearcoat: f32,
    clearcoat_roughness: f32,
    /// 1 the inner screen, 2 the outer one
    screen: u32,
    /// a pointer's ray stops at it
    occludes: bool,
}

#[derive(serde::Deserialize)]
struct Span {
    at: usize,
    len: usize,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    verts: [usize; 2],
    indices: [usize; 2],
    frames: [usize; 2],
    joints: usize,
    deg_per_frame: f32,
    /// material, first index, how many
    groups: Vec<[usize; 3]>,
    /// so many groups are opaque, those after them blended
    opaque: usize,
    mats: Vec<Mat>,
    images: Vec<Span>,
}

/// The model as the hub sends it (core devicemodel.rs `Model::web`)
pub struct Model {
    head: Header,
    /// 48 bytes each, as the GPU takes them
    verts: Vec<u8>,
    p: Vec<V3>,
    uv: Vec<[f32; 2]>,
    /// four joints and their weights
    skin: Vec<[(usize, f32); 4]>,
    idx: Vec<u32>,
    /// the joints' matrices, frame by frame from flat to closed
    frames: Vec<f32>,
    images: Vec<Vec<u8>>,
}

const VERT: usize = 48;

impl Model {
    pub fn parse(b: &[u8]) -> Option<Model> {
        let n = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize);
        if b.get(..4)? != b"X86M" {
            return None;
        }
        let base = 8 + n(4)?;
        let head: Header = serde_json::from_slice(b.get(8..base)?).ok()?;
        let part = |at: usize, len: usize| b.get(base + at..base + at + len);
        let f32s = |b: &[u8]| -> Vec<f32> { b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() };
        let verts = part(head.verts[0], head.verts[1] * VERT)?.to_vec();
        let (mut p, mut uv, mut skin) = (vec![], vec![], vec![]);
        for v in verts.chunks_exact(VERT) {
            let f = f32s(&v[..28]);
            p.push([f[0], f[1], f[2]]);
            uv.push([f[5], f[6]]);
            skin.push(std::array::from_fn(|k| (v[36 + k] as usize, v[40 + k] as f32 / 255.)));
        }
        let idx: Vec<u32> = part(head.indices[0], head.indices[1] * 4)?.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let frames = f32s(part(head.frames[0], head.frames[1] * head.joints * 64)?);
        let images = head.images.iter().map(|i| part(i.at, i.len).map(<[u8]>::to_vec)).collect::<Option<_>>()?;
        let sound = head.frames[1] > 0 && idx.iter().all(|i| (*i as usize) < p.len()) && skin.iter().flatten().all(|s| s.0 < head.joints) && head.groups.iter().all(|g| g[0] < head.mats.len() && g[1] + g[2] <= idx.len());
        sound.then_some(Model { head, verts, p, uv, skin, idx, frames, images })
    }

    /// The joints' matrices at a hinge angle: the frames either side of it blended
    fn pose(&self, deg: f32) -> Vec<f32> {
        let last = self.head.frames[1] - 1;
        let f = ((180. - deg.clamp(0., 180.)) / self.head.deg_per_frame).min(last as f32);
        let (a, n) = (f as usize, self.head.joints * 16);
        let (b, t) = ((a + 1).min(last), f - a as f32);
        (0..n).map(|k| self.frames[a * n + k] + (self.frames[b * n + k] - self.frames[a * n + k]) * t).collect()
    }

    fn vertex(&self, bones: &[f32], k: usize) -> V3 {
        let (p, mut out) = (self.p[k], [0.; 3]);
        for (j, w) in self.skin[k].iter().filter(|s| s.1 > 0.) {
            let m = &bones[j * 16..j * 16 + 16];
            for (i, o) in out.iter_mut().enumerate() {
                *o += w * (p[0] * m[i] + p[1] * m[4 + i] + p[2] * m[8 + i] + m[12 + i]);
            }
        }
        out
    }
}

/// The surfaces a pointer can meet, posed at a hinge angle
struct Hits {
    deg: f32,
    p: Vec<V3>,
    /// three corners and the screen it belongs to (0: the body)
    tris: Vec<([u32; 3], u32)>,
}

/// Where a pointer is on a screen: which one (1 the inner, 2 the outer), where on its picture
#[derive(Clone, Copy)]
struct Hit {
    screen: u32,
    x: f32,
    y: f32,
}

impl Hit {
    fn name(&self) -> &'static str {
        if self.screen == 2 { "outer" } else { "inner" }
    }
}

/// The nearest triangle a ray meets (with `only`, of that screen alone); none when that is the body
fn trace(m: &Model, h: &Hits, o: V3, d: V3, only: u32) -> Option<Hit> {
    let sub = |a: V3, b: V3| [(a[0] - b[0]) as f64, (a[1] - b[1]) as f64, (a[2] - b[2]) as f64];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let d = d.map(f64::from);
    let mut best: Option<(f64, usize, f32, f32)> = None;
    for (n, (t, screen)) in h.tris.iter().enumerate() {
        if only != 0 && *screen != only {
            continue;
        }
        let [a, b, c] = t.map(|i| h.p[i as usize]);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let k = cross(d, e2);
        let det = dot(e1, k);
        if det.abs() < 1e-12 {
            continue;
        }
        let s = sub(o, a);
        let u = dot(s, k) / det;
        let q = cross(s, e1);
        let w = dot(d, q) / det;
        let far = dot(e2, q) / det;
        if u >= -1e-4 && w >= -1e-4 && u + w <= 1.0001 && far > 0. && best.is_none_or(|b| far < b.0) {
            best = Some((far, n, u as f32, w as f32));
        }
    }
    let (_, n, u, w) = best?;
    let (t, screen) = h.tris[n];
    let [a, b, c] = t.map(|i| m.uv[i as usize]);
    let at = |i: usize| a[i] + (b[i] - a[i]) * u + (c[i] - a[i]) * w;
    (screen != 0).then(|| Hit { screen, x: at(0), y: 1. - at(1) })
}

/// How the phone is held: its roll, and the tilt that lays a half on the table in landscape
fn placement(o: &str, phi: f32) -> [f32; 2] {
    match o {
        "landscapeLeft" => [PI / 2., -PI / 2.],
        "landscapeRight" => [-PI / 2., phi - PI / 2.],
        "portraitUpsideDown" => [PI, 0.],
        _ => [0., 0.],
    }
}

/// The camera (yaw, pitch) a hinge angle is looked at from: at the outer screen folded, the inner one from where it is in
/// use (55 to 85 degrees), a book half open
fn default_view(o: &str, deg: f32) -> [f32; 2] {
    let (phi, t) = ((180. - deg).to_radians(), ((deg - 55.) / 30.).clamp(0., 1.));
    let (w, k) = (t * t * (3. - 2. * t), phi.sin().max(0.));
    if o.starts_with("landscape") {
        let out = if o == "landscapeLeft" { -70. } else { 70. };
        return [(-12. * k).to_radians(), (out + (28. - out) * w).to_radians()];
    }
    let y = -phi / 2. + (1. - w) * (-PI + phi / 2.);
    let n = rot_z([y.sin(), 0., y.cos()], placement(o, phi)[0]);
    [n[0].atan2(n[2]) + (-14. * k).to_radians(), (n[1].atan2(n[0].hypot(n[2])) + (10. * k).to_radians()).clamp(-1.5, 1.5)]
}

/// The projection of the picture last drawn, for the way back from the pointer to the phone
#[derive(Clone, Copy)]
struct Proj {
    yaw: f32,
    pitch: f32,
    roll: f32,
    tilt: f32,
    deg: f32,
    centre: V3,
    dist: f32,
    /// window pixels a pixel of the model's space
    s: f32,
    off: [f32; 2],
}

/// Where the view aims: scale, the projected box's middle, the box's centre
#[derive(Clone, Copy)]
struct Fit {
    s: f32,
    x: f32,
    y: f32,
    c: V3,
}

/// What the pointer does
enum Gesture {
    Turn([f32; 2]),
    Touch(Hit),
    /// two fingers from one mouse: apart (Ctrl) or side by side (Shift)
    Two { on: Hit, from: [f32; 2], at: [f32; 2], pinch: bool },
}

/// The finger the wheel moves
struct Wheel {
    start: [f32; 2],
    at: [f32; 2],
    on: Hit,
    last: Instant,
}

pub struct Duo {
    model: Arc<Model>,
    jobs: mpsc::Sender<gpu::Job>,
    /// a picture is being drawn; what is new since the last one
    busy: bool,
    dirty: bool,
    control: bool,
    pics: [Option<gpu::Pic>; 2],
    /// the room in window pixels, the ground's colour
    room: [f32; 2],
    ground: [f32; 3],
    // ---- the hinge and the way the phone is held: the device's, what was sent from here (when), what is drawn
    hinge: f32,
    held: String,
    sent: Option<(f32, Instant)>,
    sent_held: Option<(String, Instant)>,
    shown: Option<f32>,
    placed: String,
    /// how far the drawn placement still is from the phone's
    place_off: [f32; 2],
    // ---- the camera: where it is, the angle it is aimed for, the turn and zoom by hand
    cam: Option<[f32; 2]>,
    aimed: Option<f32>,
    orbit: [f32; 2],
    zoom: f32,
    zoom_shown: f32,
    fit: Option<Fit>,
    last: Option<Instant>,
    proj: Option<Proj>,
    hits: Option<Hits>,
    gesture: Option<Gesture>,
    wheel: Option<Wheel>,
    right: Option<Instant>,
}

impl Duo {
    /// `drawn` gets each picture (its size, BGRA) from the drawing thread, none when it can't draw
    pub fn new(model: Model, control: bool, drawn: impl Fn(Option<(u32, u32, Vec<u8>)>) + Send + 'static) -> Duo {
        let model = Arc::new(model);
        let jobs = gpu::start(model.clone(), drawn);
        Duo {
            model, jobs, busy: false, dirty: true, control, pics: [None, None], room: [0., 0.], ground: [0.; 3], hinge: 180., held: String::new(), sent: None, sent_held: None, shown: None, placed: String::new(), place_off: [0.; 2],
            cam: None, aimed: None, orbit: [0.; 2], zoom: 1., zoom_shown: 1., fit: None, last: None, proj: None, hits: None, gesture: None, wheel: None, right: None,
        }
    }

    /// The device says its hinge and how it is held
    pub fn state(&mut self, v: &Value) {
        self.hinge = v["hinge"].as_f64().map_or(self.hinge, |h| h as f32);
        if let Some(o) = v["orientation"].as_str() {
            self.held = o.into();
        }
        self.dirty = true;
    }

    /// The hinge is moved from here (the device tells of a move only when it is done)
    pub fn command(&mut self, deg: f32) {
        self.sent = Some((deg, Instant::now()));
        self.dirty = true;
    }

    /// A pose is chosen here: it moves there at once, its view too
    pub fn pose(&mut self, deg: f32, held: &str) {
        self.command(deg);
        if !held.is_empty() {
            self.sent_held = Some((held.into(), Instant::now()));
        }
        self.reset_view();
    }

    /// Back to the hinge angle's own view, from where the camera is
    pub fn reset_view(&mut self) {
        self.cam = self.cam.map(|c| [wrap(c[0] + self.orbit[0]), (c[1] + self.orbit[1]).clamp(-1.5, 1.5)]);
        (self.orbit, self.zoom, self.dirty) = ([0.; 2], 1., true);
        self.aimed = self.sent.filter(|s| s.1.elapsed().as_secs_f32() < 3.).map(|s| s.0).or(self.shown);
    }

    /// A screen's new picture: 0 the inner one, 1 the outer one
    pub fn picture(&mut self, which: usize, p: gpu::Pic) {
        self.pics[which] = Some(p);
        self.dirty = true;
    }

    pub fn drawn(&mut self) {
        self.busy = false;
    }

    /// The hinge, the camera and the framing one step on; whether they still move
    fn step(&mut self, dt: f32) -> bool {
        let since = |t: &Option<(f32, Instant)>| t.as_ref().map(|s| (s.0, s.1.elapsed().as_secs_f32()));
        let sent = since(&self.sent);
        // the angle sent from here while it moves and until the device has caught up with it
        let target = sent.filter(|(d, t)| *t < 1. || ((self.hinge - d).abs() > 1.5 && *t < 3.)).map_or(self.hinge, |s| s.0);
        let was = self.shown.unwrap_or(target);
        let (d, cap) = (target - was, SPEED * dt);
        let shown = if d.abs() < 0.05 { target } else { was + (d * (1. - (-dt * HINGE_RATE).exp())).clamp(-cap, cap) };
        self.shown = Some(shown);
        let mut moving = shown != target || sent.is_some_and(|s| s.1 < 3.);
        let ease = 1. - (-dt * SETTLE).exp();
        // held another way: it turns over from where it is drawn, and a view turned by hand is dropped
        let held = self.sent_held.as_ref().filter(|s| s.1.elapsed().as_secs_f32() < 1.5).map_or(&self.held, |s| &s.0).clone();
        if held != self.placed && ["portrait", "portraitUpsideDown", "landscapeLeft", "landscapeRight"].contains(&held.as_str()) {
            if !self.placed.is_empty() {
                let phi = (180. - shown).to_radians();
                let (a, b) = (placement(&self.placed, phi), placement(&held, phi));
                self.place_off = [wrap(self.place_off[0] + a[0] - b[0]), self.place_off[1] + a[1] - b[1]];
                self.reset_view();
            }
            self.placed = held;
        }
        if self.place_off != [0.; 2] {
            self.place_off = self.place_off.map(|x| x * (1. - ease));
            if self.place_off[0].abs() + self.place_off[1].abs() < 0.001 {
                self.place_off = [0.; 2];
            }
            moving = true;
        }
        // moved from elsewhere and done: the view follows. A hinge dragged here is looked at from where the view stands.
        let quiet = sent.is_none_or(|(d, t)| t > 3. && (self.hinge - d).abs() > 1.5);
        if self.aimed.is_none_or(|a| quiet && (self.hinge - a).abs() > 1. && (shown - self.hinge).abs() < 0.5) {
            self.aimed = Some(shown);
        }
        let want = default_view(&self.placed, self.aimed.unwrap_or(shown));
        self.cam = Some(match self.cam {
            None => want,
            Some(c) => {
                let (dy, dp) = (wrap(want[0] - c[0]), want[1] - c[1]);
                moving |= dy.abs() + dp.abs() > 0.002;
                [c[0] + dy * ease, c[1] + dp * ease]
            }
        });
        if self.zoom_shown != self.zoom {
            self.zoom_shown += (self.zoom - self.zoom_shown) * ease;
            if (self.zoom_shown - self.zoom).abs() < self.zoom * 0.001 {
                self.zoom_shown = self.zoom;
            }
            moving = true;
        }
        moving
    }

    /// Draws the phone for a room (window pixels, `scale` of the screen's each) when anything has changed
    pub fn draw(&mut self, room: [f32; 2], scale: f32, ground: [f32; 3]) {
        if room != self.room || ground != self.ground {
            (self.room, self.ground, self.dirty) = (room, ground, true);
        }
        if self.busy || !self.dirty || room[0] < 50. || room[1] < 50. {
            return;
        }
        // (after a rest the first step is a frame's, not the rest's)
        let dt = self.last.map_or(0., |t| t.elapsed().as_secs_f32()).min(0.05);
        self.last = Some(Instant::now());
        let mut moving = self.step(dt);
        let (shown, cam) = (self.shown.unwrap_or(180.), self.cam.unwrap_or_default());
        let (yaw, pitch) = (cam[0] + self.orbit[0], (cam[1] + self.orbit[1]).clamp(-1.5, 1.5));
        let [r, t] = placement(&self.placed, (180. - shown).to_radians());
        let (roll, tilt) = (r + self.place_off[0], t + self.place_off[1]);
        let view = |p: V3| rot_x(rot_y(rot_x(rot_z(p, roll), tilt), yaw), pitch);
        let bones = self.model.pose(shown);
        let size = 2. * (INNER[0] / 2. + BEZEL) + OUTER[1] + 2. * BEZEL;
        let dist = 2.4 * size;
        // the box round the phone fits the room: every 8th vertex tells it
        let pts: Vec<V3> = (0..self.model.p.len()).step_by(8).map(|k| view(self.model.vertex(&bones, k))).collect();
        let span = |i: usize| pts.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[i]), b.max(p[i])));
        let c: V3 = std::array::from_fn(|i| { let (a, b) = span(i); (a + b) / 2. });
        let flat: Vec<[f32; 2]> = pts.iter().map(|p| { let k = dist / (dist - p[2] + c[2]).max(1.); [(p[0] - c[0]) * k, (c[1] - p[1]) * k] }).collect();
        let span = |i: usize| flat.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p[i]), b.max(p[i])));
        let ((x0, x1), (y0, y1)) = (span(0), span(1));
        let want = Fit { s: (room[0] / (x1 - x0).max(1.)).min(room[1] / (y1 - y0).max(1.)) * 0.9, x: (x0 + x1) / 2., y: (y0 + y1) / 2., c };
        let fit = self.fit.map_or(want, |f| {
            let k = 1. - (-dt * SETTLE).exp();
            let l = |a: f32, b: f32| a + (b - a) * k;
            let n = Fit { s: l(f.s, want.s), x: l(f.x, want.x), y: l(f.y, want.y), c: std::array::from_fn(|i| l(f.c[i], want.c[i])) };
            moving |= (n.s - want.s).abs() > want.s * 0.001 || (n.x - want.x).hypot(n.y - want.y) * n.s > 0.5;
            n
        });
        self.fit = Some(fit);
        let s = fit.s * self.zoom_shown;
        let half = [room[0] / 2., room[1] / 2.];
        let off = [half[0] - fit.x * s, half[1] - fit.y * s];
        self.proj = Some(Proj { yaw, pitch, roll, tilt, deg: shown, centre: fit.c, dist, s, off });
        // a soft shadow on the floor under it
        let wide = (x1 - x0) * s * 0.46;
        let shadow = [off[0] + fit.x * s, off[1] + y1 * s + 6. + wide * 0.014, wide, wide * 0.084];
        // (at most 4.5 million pixels: 60 pictures a second on a laptop)
        let k = scale.min((4.5e6 / (room[0] * room[1])).sqrt());
        let job = gpu::Job {
            size: [(room[0] * k).round() as u32, (room[1] * k).round() as u32],
            ground: self.ground,
            shadow: shadow.map(|x| x * k),
            rot: [view([1., 0., 0.]), view([0., 1., 0.]), view([0., 0., 1.])],
            centre: fit.c,
            fit: [s / half[0], s / half[1], (off[0] - half[0]) / half[0], -(off[1] - half[1]) / half[1]],
            depth: [dist, (dist - size).max(1.), dist + size],
            bones,
            pics: std::mem::take(&mut self.pics),
        };
        (self.busy, self.dirty) = (self.jobs.send(job).is_ok(), moving);
    }

    // ---- the pointer, in the room's pixels; each answers with the messages for the device

    fn ray(&self, at: [f32; 2]) -> Option<(V3, V3)> {
        let p = self.proj?;
        let back = |v: V3| rot_z(rot_x(rot_y(rot_x(v, -p.pitch), -p.yaw), -p.tilt), -p.roll);
        let c = p.centre;
        Some((back([c[0], c[1], p.dist + c[2]]), back([(at[0] - p.off[0]) / p.s, -(at[1] - p.off[1]) / p.s, -p.dist])))
    }

    /// The screen under the pointer (with `only`: that screen, whatever is in front)
    fn hit(&mut self, at: [f32; 2], only: u32) -> Option<Hit> {
        let ((o, d), deg) = (self.ray(at)?, self.proj?.deg);
        if self.hits.as_ref().is_none_or(|h| h.deg != deg) {
            let (m, bones) = (&self.model, self.model.pose(deg));
            let tris = m.head.groups.iter().map(|g| (&m.head.mats[g[0]], g)).filter(|(t, _)| t.occludes).flat_map(|(t, g)| m.idx[g[1]..g[1] + g[2]].chunks_exact(3).map(|i| ([i[0], i[1], i[2]], t.screen))).collect();
            self.hits = Some(Hits { deg, p: (0..m.p.len()).map(|k| m.vertex(&bones, k)).collect(), tris });
        }
        trace(&self.model, self.hits.as_ref()?, o, d, only)
    }

    /// Where the pointer is on the screen a touch began on (across the crease it goes on)
    fn follow(&mut self, at: [f32; 2], on: Hit) -> [f32; 2] {
        self.hit(at, on.screen).map_or([on.x, on.y], |h| [h.x, h.y]).map(|x| x.clamp(0., 1.))
    }

    fn touch(&mut self, p: &str, at: [f32; 2], on: Hit) -> Value {
        let [x, y] = self.follow(at, on);
        json!({"t": "touch", "p": p, "x": x, "y": y, "s": on.name()})
    }

    fn two(p: &str, on: Hit, from: [f32; 2], at: [f32; 2], pinch: bool) -> Value {
        let c = |x: f32| x.clamp(0., 1.);
        let [a, b] = if pinch { let d = [at[0] - from[0] + 0.06, at[1] - from[1]]; [[from[0] + d[0], from[1] + d[1]], [from[0] - d[0], from[1] - d[1]]] } else { [[at[0] - 0.05, at[1]], [at[0] + 0.05, at[1]]] };
        json!({"t": "touch2", "p": p, "x1": c(a[0]), "y1": c(a[1]), "x2": c(b[0]), "y2": c(b[1]), "s": on.name()})
    }

    pub fn down(&mut self, at: [f32; 2], button: MouseButton, m: Modifiers) -> Option<Value> {
        if button != MouseButton::Left || m.alt {
            let twice = self.right.replace(Instant::now()).is_some_and(|t| t.elapsed().as_millis() < 350);
            if twice {
                self.right = None;
                self.reset_view();
            }
            self.gesture = (!twice).then_some(Gesture::Turn(at));
            return None;
        }
        let Some(on) = self.control.then(|| self.hit(at, 0)).flatten() else {
            self.gesture = Some(Gesture::Turn(at));
            return None;
        };
        if m.control || m.platform || m.shift {
            let (p, pinch) = (self.follow(at, on), !m.shift);
            self.gesture = Some(Gesture::Two { on, from: p, at: p, pinch });
            return Some(Self::two("down", on, p, p, pinch));
        }
        self.gesture = Some(Gesture::Touch(on));
        Some(self.touch("down", at, on))
    }

    pub fn moved(&mut self, at: [f32; 2]) -> Option<Value> {
        match self.gesture.take()? {
            Gesture::Turn(was) => {
                self.orbit = [self.orbit[0] - (at[0] - was[0]) * 0.008, self.orbit[1] + (at[1] - was[1]) * 0.008];
                (self.dirty, self.gesture) = (true, Some(Gesture::Turn(at)));
                None
            }
            Gesture::Touch(on) => {
                self.gesture = Some(Gesture::Touch(on));
                Some(self.touch("move", at, on))
            }
            Gesture::Two { on, from, pinch, .. } => {
                let p = self.follow(at, on);
                self.gesture = Some(Gesture::Two { on, from, at: p, pinch });
                Some(Self::two("move", on, from, p, pinch))
            }
        }
    }

    pub fn up(&mut self, at: [f32; 2]) -> Option<Value> {
        match self.gesture.take()? {
            Gesture::Turn(_) => None,
            Gesture::Touch(on) => Some(self.touch("up", at, on)),
            Gesture::Two { on, from, at, pinch } => Some(Self::two("up", on, from, at, pinch)),
        }
    }

    /// The wheel by (dx, dy) pixels: a zoom off the screens or with Alt, else a finger that drags what is under it
    pub fn wheel(&mut self, at: [f32; 2], [dx, dy]: [f32; 2], alt: bool) -> Vec<Value> {
        let on = if self.wheel.is_some() { None } else if self.control && !alt { self.hit(at, 0) } else { None };
        if self.wheel.is_none() && on.is_none() {
            self.zoom = (self.zoom * (-dy * 0.002).exp()).clamp(0.4, 5.);
            (self.zoom_shown, self.dirty) = (self.zoom, true);
            return vec![];
        }
        if self.gesture.is_some() {
            return vec![];
        }
        let say = |p: &str, at: [f32; 2], on: Hit| json!({"t": "touch", "p": p, "x": at[0], "y": at[1], "edge": false, "s": on.name()});
        let mut out = vec![];
        if let Some(on) = on {
            let start = [on.x.clamp(0.1, 0.9), on.y.clamp(0.15, 0.85)];
            out.push(say("down", start, on));
            self.wheel = Some(Wheel { start, at: start, on, last: Instant::now() });
        }
        let (Some(w), Some(p)) = (&mut self.wheel, self.proj) else { return out };
        let size = if w.on.screen == 2 { OUTER } else { INNER };
        w.at = [w.at[0] - dx / (size[0] * p.s), w.at[1] - dy / (size[1] * p.s)];
        w.last = Instant::now();
        if (0.05..0.95).contains(&w.at[0]) && (0.08..0.92).contains(&w.at[1]) {
            out.push(say("move", w.at, w.on));
        } else {
            // the finger is at the edge: it is lifted and begins again
            out.push(say("up", w.at.map(|x| x.clamp(0., 1.)), w.on));
            w.at = w.start;
            out.push(say("down", w.start, w.on));
        }
        out
    }

    /// The wheel has rested: its finger is lifted
    pub fn wheel_rests(&mut self) -> Option<Value> {
        self.wheel.take_if(|w| w.last.elapsed().as_millis() >= 140).map(|w| json!({"t": "touch", "p": "up", "x": w.at[0], "y": w.at[1], "s": w.on.name()}))
    }
}

pub use gpu::Pic;

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat square of the inner screen, one joint that stays
    fn square() -> Model {
        let one: Vec<f32> = (0..16).map(|k| if k % 5 == 0 { 1. } else { 0. }).collect();
        let head = json!({"verts": [0, 4], "indices": [0, 6], "frames": [0, 1], "joints": 1, "degPerFrame": 1.5, "groups": [[0, 0, 6]], "opaque": 1, "images": [],
            "mats": [{"base": [1, 1, 1], "metallic": 0, "roughness": 1, "opacity": 1, "clearcoat": 0, "clearcoatRoughness": 0, "screen": 1, "occludes": true}]});
        let p = vec![[-1000., -700., 0.], [1000., -700., 0.], [1000., 700., 0.], [-1000., 700., 0.]];
        Model { head: serde_json::from_value(head).unwrap(), verts: vec![], p, uv: vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]], skin: vec![[(0, 1.), (0, 0.), (0, 0.), (0, 0.)]; 4], idx: vec![0, 1, 2, 0, 2, 3], frames: one, images: vec![] }
    }

    #[test]
    fn a_ray_finds_its_place_on_the_picture() {
        let m = square();
        let h = Hits { deg: 180., p: m.p.clone(), tris: vec![([0, 1, 2], 1), ([0, 2, 3], 1)] };
        let hit = trace(&m, &h, [500., 350., 5000.], [0., 0., -1.], 0).unwrap();
        assert!((hit.x - 0.75).abs() < 1e-4 && (hit.y - 0.25).abs() < 1e-4 && hit.name() == "inner");
        assert!(trace(&m, &h, [1500., 0., 5000.], [0., 0., -1.], 0).is_none());
        assert!(trace(&m, &h, [500., 350., 5000.], [0., 0., -1.], 2).is_none());
    }

    #[test]
    fn open_is_faced_and_closed_shows_its_back() {
        assert!(default_view("portrait", 180.)[0].abs() < 1e-4);
        assert!((default_view("portrait", 0.)[0].abs() - PI).abs() < 1e-4);
    }
}
