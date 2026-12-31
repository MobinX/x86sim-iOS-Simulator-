//! What the app needs of the machine it runs on: its settings, files saved and picked, the speakers and the microphone
use serde_json::{Value, json};

/// A setting kept for this person (the browser's storage, a file on the desktop)
pub fn pref(key: &str) -> Value {
    imp::prefs()[key].clone()
}

pub fn set_pref(key: &str, v: Value) {
    let mut p = imp::prefs();
    if !p.is_object() {
        p = json!({});
    }
    p[key] = v;
    imp::keep(&p.to_string());
}

/// A file's name from a device's: no slashes, the time in it
pub fn file_name(what: &str, device: &str, ext: &str) -> String {
    format!("x86Sim {what} {} {}.{ext}", device.replace(['/', '\\'], "-"), imp::stamp())
}

pub use imp::*;

/// What the browser tells the app
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
pub enum Said {
    /// its address now (what follows #)
    At(String),
    /// an app file dropped on the page: where, the file
    Dropped(f32, f32, Picked),
}

#[cfg(not(target_family = "wasm"))]
mod imp {
    use super::*;
    use crate::net;
    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
    use gpui_kit::{App, ExternalPaths, PathPromptOptions, Task};
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};

    fn file() -> PathBuf {
        let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("x86sim/app.json")
    }
    pub fn prefs() -> Value {
        std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
    }
    pub fn keep(s: &str) {
        let f = file();
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, s);
    }
    pub fn stamp() -> String {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        s.to_string()
    }
    /// The person's downloads folder
    fn downloads() -> PathBuf {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let asked = Command::new("xdg-user-dir").arg("DOWNLOAD").output().ok().map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).filter(|p| p.is_dir());
        asked.unwrap_or_else(|| if home.join("Downloads").is_dir() { home.join("Downloads") } else { home })
    }
    /// Saves a file; says where
    pub fn save(name: String, b: Vec<u8>, cx: &App) -> Task<Result<String, String>> {
        cx.background_executor().spawn(async move {
            let f = downloads().join(name);
            std::fs::write(&f, b).map_err(|e| e.to_string())?;
            Ok(format!("Saved {}", f.display()))
        })
    }
    /// Saves what the hub has at `path`
    pub fn save_url(path: String, name: String, cx: &App) -> Task<Result<String, String>> {
        cx.background_executor().spawn(async move {
            let f = downloads().join(name);
            std::fs::write(&f, net::bytes(&path)?).map_err(|e| e.to_string())?;
            Ok(format!("Saved {}", f.display()))
        })
    }
    /// An app to install: a file or a folder of this machine, which the hub reads itself
    pub struct Picked(PathBuf);

    impl Picked {
        pub fn of(p: &ExternalPaths) -> Option<Picked> {
            p.paths().first().cloned().map(Picked)
        }
        pub fn name(&self) -> String {
            self.0.file_name().map(|n| n.to_string_lossy().into()).unwrap_or_default()
        }
    }
    pub fn pick_app(cx: &App) -> Task<Option<Picked>> {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: true, multiple: false, prompt: Some("Install".into()) });
        cx.spawn(async move |_| asked.await.ok()?.ok()??.into_iter().next().map(Picked))
    }
    /// Installs `a` with `POST path`
    pub fn install(path: String, a: Picked, _: UnboundedSender<f64>, cx: &App) -> Task<Result<Value, String>> {
        net::request(path, Some(json!({"path": a.0})), cx)
    }

    // the desktop has no address bar, no tab
    pub fn events() -> UnboundedReceiver<Said> {
        futures::channel::mpsc::unbounded().1
    }
    pub fn hash() -> String {
        String::new()
    }
    pub fn set_hash(_: &str) {}
    pub fn hidden() -> bool {
        false
    }
    pub fn near() -> bool {
        true
    }
    pub fn reload() {}
    pub fn sign_in(_: &str) {}
    pub fn leave_to(url: &str, cx: &App) {
        cx.open_url(url);
    }

    /// The device's sound (16-bit stereo, 48 kHz) to the speakers and the microphone from this machine, through
    /// PipeWire's or PulseAudio's own tool, as x86Sim's simaudio plays it
    pub struct Sound {
        out: Option<(Child, std::sync::mpsc::SyncSender<Vec<u8>>)>,
        mic: Option<Child>,
    }

    fn tool(record: bool, rate_mono: bool) -> Option<Child> {
        let ch = if rate_mono { "1" } else { "2" };
        let mut pw = Command::new("pw-cat");
        pw.args([if record { "-r" } else { "-p" }, "-a", "--rate", "48000", "--channels", ch, "--format", "s16", "--latency", "20ms", "-"]);
        let mut pa = Command::new(if record { "parec" } else { "pacat" });
        pa.args(["--raw", "--rate=48000", "--format=s16le", "--latency-msec=20"]).arg(format!("--channels={ch}"));
        for mut c in [pw, pa] {
            c.stderr(Stdio::null());
            if record { c.stdin(Stdio::null()).stdout(Stdio::piped()) } else { c.stdin(Stdio::piped()).stdout(Stdio::null()) };
            if let Ok(mut p) = c.spawn() {
                // (a tool that doesn't know these options ends at once)
                std::thread::sleep(std::time::Duration::from_millis(60));
                if matches!(p.try_wait(), Ok(None)) {
                    return Some(p);
                }
            }
        }
        None
    }

    impl Sound {
        pub fn codec() -> String {
            "pcm".into()
        }
        pub fn new() -> Sound {
            Sound { out: None, mic: None }
        }
        pub fn can_record(&self) -> bool {
            true
        }
        pub fn play(&mut self, on: bool) -> bool {
            if let Some((mut p, _)) = self.out.take() {
                let _ = p.kill();
                let _ = p.wait();
            }
            if on {
                self.out = tool(false, false).and_then(|mut p| {
                    // a player that stalls holds up its own thread, not the app
                    let (mut w, (tx, rx)) = (p.stdin.take()?, std::sync::mpsc::sync_channel::<Vec<u8>>(20));
                    std::thread::spawn(move || rx.into_iter().all(|b| w.write_all(&b).is_ok()));
                    Some((p, tx))
                });
            }
            self.out.is_some()
        }
        /// A sound packet's payload, at `volume`
        pub fn packet(&mut self, _kind: u8, b: &[u8], volume: f32) {
            let Some((_, tx)) = &self.out else { return };
            let scaled: Vec<u8> = b.chunks_exact(2).flat_map(|s| ((i16::from_le_bytes([s[0], s[1]]) as f32 * volume) as i16).to_le_bytes()).collect();
            let _ = tx.try_send(scaled);
        }
        /// The microphone, 10 ms at a time to `to`
        pub fn record(&mut self, on: bool, to: impl Fn(Vec<u8>) + Send + 'static) -> bool {
            if let Some(mut p) = self.mic.take() {
                let _ = p.kill();
                let _ = p.wait();
            }
            if on && let Some(mut p) = tool(true, true) {
                if let Some(mut r) = p.stdout.take() {
                    std::thread::spawn(move || {
                        let mut b = [0u8; 960];
                        while std::io::Read::read_exact(&mut r, &mut b).is_ok() {
                            to(b.to_vec());
                        }
                    });
                }
                self.mic = Some(p);
            }
            self.mic.is_some()
        }
    }

    impl Drop for Sound {
        fn drop(&mut self) {
            self.play(false);
            self.record(false, |_| ());
        }
    }

    /// A video of the screen: x86Sim's own recorder (x86sim io recordVideo), stopped by a signal as at a prompt
    pub struct Recording(Child, PathBuf);

    impl Recording {
        pub fn start(id: &str, name: String, _: &crate::picture::Picture) -> Result<Recording, String> {
            let f = downloads().join(name);
            let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("x86sim"))).filter(|p| p.is_file());
            let c = Command::new(beside.unwrap_or_else(|| "x86sim".into())).args(["--phone", id.trim_start_matches("device-a64-"), "io", "recordVideo", "--force"]).arg(&f).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            c.map(|c| Recording(c, f)).map_err(|e| format!("x86sim io recordVideo: {e}"))
        }
        pub fn stop(mut self, _: &crate::picture::Picture) -> String {
            let _ = Command::new("kill").args(["-INT", &self.0.id().to_string()]).status();
            std::thread::spawn(move || self.0.wait());
            format!("Saved {}", self.1.display())
        }
    }
    pub const VIDEO: &str = "mp4";
}

#[cfg(target_family = "wasm")]
mod imp {
    use super::*;
    use crate::net;
    use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
    use gpui_kit::{App, ExternalPaths, Task};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/js/host.js")]
    extern "C" {
        #[wasm_bindgen(js_name = saveBytes)]
        fn save_bytes(name: &str, b: &[u8]);
        #[wasm_bindgen(js_name = saveUrl)]
        fn save_href(url: &str, name: &str);
        #[wasm_bindgen(js_name = backTo)]
        pub fn back_to(hash: &str);
        #[wasm_bindgen(js_name = newWindow)]
        pub fn new_window(hash: &str);
        #[wasm_bindgen(catch, js_name = pickFile)]
        async fn pick_file() -> Result<JsValue, JsValue>;
        #[wasm_bindgen(catch, js_name = sendFile)]
        async fn send_file(url: &str, f: &web_sys::File, part: &Closure<dyn Fn(f64)>) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(js_name = listen)]
        fn listen(at: &Closure<dyn Fn(String)>, drop: &Closure<dyn Fn(f32, f32, web_sys::File)>);
        #[wasm_bindgen(js_name = setHash)]
        pub fn set_hash(hash: &str);
        #[wasm_bindgen(js_name = stamp)]
        fn now() -> String;
        type Audio;
        #[wasm_bindgen(constructor)]
        fn new() -> Audio;
        #[wasm_bindgen(method)]
        fn play(this: &Audio, on: bool) -> bool;
        #[wasm_bindgen(method)]
        fn packet(this: &Audio, kind: u8, b: &[u8], volume: f32);
        #[wasm_bindgen(method)]
        fn record(this: &Audio, on: bool, to: &Closure<dyn Fn(Vec<u8>)>) -> bool;
        #[wasm_bindgen(method, getter, js_name = canMic)]
        fn can_mic(this: &Audio) -> bool;
        #[wasm_bindgen(js_name = audioCodec)]
        fn audio_codec() -> String;
    }

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
    pub fn prefs() -> Value {
        storage().and_then(|s| s.get_item("x86sim_app").ok()?).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
    }
    pub fn keep(s: &str) {
        let _ = storage().map(|t| t.set_item("x86sim_app", s));
    }
    pub fn stamp() -> String {
        now()
    }
    pub fn save(name: String, b: Vec<u8>, _: &App) -> Task<Result<String, String>> {
        save_bytes(&name, &b);
        Task::ready(Ok(String::new()))
    }
    pub fn save_url(path: String, name: String, _: &App) -> Task<Result<String, String>> {
        save_href(&net::with_token(&path), &name);
        Task::ready(Ok(String::new()))
    }
    /// An app to install: the browser's File
    pub struct Picked(web_sys::File);

    impl Picked {
        pub fn of(_: &ExternalPaths) -> Option<Picked> {
            None
        }
        pub fn name(&self) -> String {
            self.0.name()
        }
    }
    pub fn pick_app(cx: &App) -> Task<Option<Picked>> {
        cx.spawn(async move |_| pick_file().await.ok()?.dyn_into().ok().map(Picked))
    }
    /// Sends `a` with `POST path`; `part` hears how far it is
    pub fn install(path: String, a: Picked, part: UnboundedSender<f64>, cx: &App) -> Task<Result<Value, String>> {
        cx.spawn(async move |_| {
            let part = Closure::<dyn Fn(f64)>::new(move |x| { let _ = part.unbounded_send(x); });
            match send_file(&net::with_token(&path), &a.0, &part).await {
                Ok(v) => Ok(v.as_string().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()),
                Err(e) => Err(e.as_string().unwrap_or_else(|| format!("{e:?}"))),
            }
        })
    }

    pub fn events() -> UnboundedReceiver<Said> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let tx2 = tx.clone();
        let at = Closure::<dyn Fn(String)>::new(move |h| { let _ = tx.unbounded_send(Said::At(h)); });
        let drop = Closure::<dyn Fn(f32, f32, web_sys::File)>::new(move |x, y, f| { let _ = tx2.unbounded_send(Said::Dropped(x, y, Picked(f))); });
        listen(&at, &drop);
        // (for as long as the page is there)
        (at.forget(), drop.forget());
        rx
    }
    fn location() -> web_sys::Location {
        web_sys::window().expect("window").location()
    }
    pub fn hash() -> String {
        location().hash().unwrap_or_default()
    }
    pub fn hidden() -> bool {
        web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
    }
    /// The hub is this machine or on its network
    pub fn near() -> bool {
        let h = location().hostname().unwrap_or_default();
        let private = |b: &str| b.split_once('.').and_then(|(n, _)| n.parse::<u8>().ok()).is_some_and(|n| (16..32).contains(&n));
        h == "localhost" || h == "[::1]" || h.ends_with(".local") || ["127.", "10.", "192.168."].iter().any(|p| h.starts_with(p)) || h.strip_prefix("172.").is_some_and(private)
    }
    pub fn reload() {
        let _ = location().reload();
    }
    /// This page again with the owner's token (the hub keeps it in a cookie)
    pub fn sign_in(token: &str) {
        let _ = location().set_href(&format!("/?t={}{}", net::enc(token), hash()));
    }
    pub fn leave_to(url: &str, _: &App) {
        let _ = location().set_href(url);
    }

    pub struct Sound(Audio, Option<Closure<dyn Fn(Vec<u8>)>>);

    impl Sound {
        pub fn new() -> Sound {
            Sound(Audio::new(), None)
        }
        pub fn can_record(&self) -> bool {
            self.0.can_mic()
        }
        pub fn play(&mut self, on: bool) -> bool {
            self.0.play(on)
        }
        pub fn packet(&mut self, kind: u8, b: &[u8], volume: f32) {
            self.0.packet(kind, b, volume);
        }
        pub fn record(&mut self, on: bool, to: impl Fn(Vec<u8>) + 'static) -> bool {
            let c = Closure::<dyn Fn(Vec<u8>)>::new(to);
            let r = self.0.record(on, &c);
            self.1 = Some(c);
            r
        }
        pub fn codec() -> String {
            audio_codec()
        }
    }

    impl Drop for Sound {
        fn drop(&mut self) {
            self.0.play(false);
            self.record(false, |_| ());
        }
    }

    /// A video of the picture's canvas (MediaRecorder)
    pub struct Recording(String);

    impl Recording {
        pub fn start(_: &str, name: String, p: &crate::picture::Picture) -> Result<Recording, String> {
            if p.record(true, "") { Ok(Recording(name)) } else { Err("This browser can't record".into()) }
        }
        pub fn stop(self, p: &crate::picture::Picture) -> String {
            p.record(false, &self.0);
            String::new()
        }
    }
    pub const VIDEO: &str = "webm";
}
