//! The hub (core share/server.rs): its JSON API and a device's socket. On the desktop std sockets to a hub on this
//! machine, in the browser fetch and WebSocket to the hub that served the page.
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::{App, Task};
use serde_json::Value;

/// What a device's socket says
pub enum Ev {
    Text(Value),
    /// a video packet (core share/video.rs `packet`)
    Packet(Packet),
    Closed,
}

/// A video packet's header: kind (1 H.264, 2 JPEG, 6 BGRX), key frame, size, capture time (µs)
#[derive(Clone, Copy, Debug)]
pub struct Head {
    pub kind: u8,
    pub key: bool,
    pub w: u32,
    pub h: u32,
    pub t_us: u64,
}

pub const HEAD: usize = 14;

impl Head {
    pub fn of(b: &[u8]) -> Option<Head> {
        let b = b.get(..HEAD)?;
        let u = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as u32;
        Some(Head { kind: b[0], key: b[1] == 1, w: u(2), h: u(4), t_us: u64::from_le_bytes(b[6..14].try_into().ok()?) })
    }
}

/// `s` in a URL's path or query
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A packet's kind (HEAD)
pub fn kind(p: &Packet) -> u8 {
    imp::part(p, 0, 1).first().copied().unwrap_or(0)
}

/// A packet without its header
pub fn payload(p: &Packet) -> Vec<u8> {
    imp::part(p, HEAD, usize::MAX)
}

pub use imp::*;

#[cfg(not(target_family = "wasm"))]
mod imp {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::OnceLock;
    use tungstenite::{Message, WebSocket, protocol::Role};

    pub type Packet = Vec<u8>;

    pub(super) fn part(p: &Packet, from: usize, to: usize) -> Vec<u8> {
        p.get(from..to.min(p.len())).unwrap_or_default().to_vec()
    }

    static HUB: OnceLock<(String, String)> = OnceLock::new();

    pub fn set_hub(url: String, token: String) {
        let _ = HUB.set((url.trim_start_matches("http://").trim_end_matches('/').to_string(), token));
    }

    fn hub() -> (&'static str, &'static str) {
        HUB.get().map_or(("127.0.0.1:7380", ""), |h| (&h.0, &h.1))
    }

    /// `path` as an address with the token, for what opens outside the app
    pub fn with_token(path: &str) -> String {
        let (host, token) = hub();
        let t = if token.is_empty() { String::new() } else { format!("{}t={}", if path.contains('?') { "&" } else { "?" }, enc(token)) };
        format!("http://{host}{path}{t}")
    }

    /// A file of the hub's
    pub fn file(path: String, cx: &App) -> Task<Result<Vec<u8>, String>> {
        cx.background_executor().spawn(async move { bytes(&path) })
    }

    /// What the hub answers to `GET path`, a file for one
    pub fn bytes(path: &str) -> Result<Vec<u8>, String> {
        ask(path, None).and_then(|(ok, b)| if ok { Ok(b) } else { Err(String::from_utf8_lossy(&b).into()) })
    }

    fn call(path: &str, body: Option<Value>) -> Result<Value, String> {
        let (ok, b) = ask(path, body)?;
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        if ok { Ok(v) } else { Err(v["error"].as_str().map_or_else(|| "the hub refused it".into(), String::from)) }
    }

    /// One request: whether it was done, the answer's body
    fn ask(path: &str, body: Option<Value>) -> Result<(bool, Vec<u8>), String> {
        let (host, token) = hub();
        let mut s = TcpStream::connect(host).map_err(|e| format!("the hub ({host}): {e}"))?;
        let auth = if token.is_empty() { String::new() } else { format!("Authorization: Bearer {token}\r\n") };
        let (verb, body) = body.map_or(("GET", String::new()), |b| ("POST", b.to_string()));
        write!(s, "{verb} {path} HTTP/1.1\r\nHost: {host}\r\nX-X86sim: 1\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|e| e.to_string())?;
        let mut r = Vec::new();
        s.read_to_end(&mut r).map_err(|e| e.to_string())?;
        let at = r.windows(4).position(|w| w == b"\r\n\r\n").ok_or("the hub's answer is cut off")?;
        let ok = r.get(9..12).is_some_and(|c| c[0] == b'2');
        Ok((ok, r.split_off(at + 4)))
    }

    pub fn request(path: String, body: Option<Value>, cx: &App) -> Task<Result<Value, String>> {
        cx.background_executor().spawn(async move { call(&path, body) })
    }

    #[derive(Clone)]
    pub struct Say(std::sync::mpsc::Sender<Message>);

    impl Say {
        /// the microphone's next 10 ms (core share/audio.rs)
        pub fn mic(&self, b: Vec<u8>) {
            let _ = self.0.send(Message::binary([&[5], &b[..]].concat()));
        }
    }

    pub struct Socket(Say, TcpStream);

    impl Socket {
        pub fn open(path: &str, (n, tx): (u64, UnboundedSender<(u64, Ev)>)) -> Option<Socket> {
            let (host, token) = hub();
            let s = TcpStream::connect(host).ok()?;
            let _ = s.set_nodelay(true);
            let t = if token.is_empty() { String::new() } else { format!("&t={}", enc(token)) };
            let mut c = tungstenite::protocol::WebSocketConfig::default();
            c.max_message_size = Some(128 << 20);
            c.max_frame_size = Some(128 << 20);
            let (mut r, _) = tungstenite::client::client_with_config(format!("ws://{host}{path}{t}"), s.try_clone().ok()?, Some(c)).ok()?;
            let mut w = WebSocket::from_raw_socket(s.try_clone().ok()?, Role::Client, None);
            std::thread::spawn(move || {
                loop {
                    let ev = match r.read() {
                        Ok(Message::Binary(b)) => Ev::Packet(b.into()),
                        Ok(Message::Text(t)) => Ev::Text(serde_json::from_str(&t).unwrap_or(Value::Null)),
                        Ok(Message::Close(_)) | Err(_) => break,
                        Ok(_) => continue,
                    };
                    if tx.unbounded_send((n, ev)).is_err() {
                        return;
                    }
                }
                let _ = tx.unbounded_send((n, Ev::Closed));
            });
            let (say, said) = std::sync::mpsc::channel::<Message>();
            std::thread::spawn(move || {
                for m in said {
                    if w.send(m).is_err() {
                        break;
                    }
                }
            });
            Some(Socket(Say(say), s))
        }
        pub fn send(&self, v: &Value) {
            let _ = self.0.0.send(Message::text(v.to_string()));
        }
        pub fn say(&self) -> Say {
            self.0.clone()
        }
    }

    impl Drop for Socket {
        fn drop(&mut self) {
            let _ = self.1.shutdown(std::net::Shutdown::Both);
        }
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use super::*;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use wasm_bindgen_futures::JsFuture;

    pub type Packet = js_sys::ArrayBuffer;

    pub(super) fn part(p: &Packet, from: usize, to: usize) -> Vec<u8> {
        js_sys::Uint8Array::new(p).subarray(from as u32, to.min(p.byte_length() as usize) as u32).to_vec()
    }


    fn window() -> web_sys::Window {
        web_sys::window().expect("window")
    }

    /// The link's token (`?t=`), kept for this tab
    fn token() -> String {
        let q = window().location().search().unwrap_or_default();
        let store = window().session_storage().ok().flatten();
        match q.trim_start_matches('?').split('&').find_map(|p| p.strip_prefix("t=")) {
            Some(t) => {
                store.map(|s| s.set_item("x86sim_t", t));
                t.into()
            }
            None => store.and_then(|s| s.get_item("x86sim_t").ok().flatten()).unwrap_or_default(),
        }
    }

    pub fn with_token(path: &str) -> String {
        let t = token();
        if t.is_empty() { path.into() } else { format!("{path}{}t={}", if path.contains('?') { "&" } else { "?" }, enc(&t)) }
    }

    pub fn file(path: String, cx: &App) -> Task<Result<Vec<u8>, String>> {
        cx.spawn(async move |_| {
            let get = async {
                let r: web_sys::Response = JsFuture::from(window().fetch_with_str(&with_token(&path))).await?.unchecked_into();
                Ok::<_, JsValue>(js_sys::Uint8Array::new(&JsFuture::from(r.array_buffer()?).await?).to_vec())
            };
            get.await.map_err(|e| format!("{e:?}"))
        })
    }

    async fn call(path: String, body: Option<Value>) -> Result<Value, JsValue> {
        let (init, headers) = (web_sys::RequestInit::new(), web_sys::Headers::new()?);
        headers.set("X-X86sim", "1")?;
        let t = token();
        if !t.is_empty() {
            headers.set("Authorization", &format!("Bearer {t}"))?;
        }
        if let Some(b) = body {
            init.set_method("POST");
            headers.set("Content-Type", "application/json")?;
            init.set_body(&b.to_string().into());
        }
        init.set_headers(&headers);
        let r: web_sys::Response = JsFuture::from(window().fetch_with_str_and_init(&path, &init)).await?.unchecked_into();
        let v: Value = JsFuture::from(r.text()?).await?.as_string().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        if r.ok() { Ok(v) } else { Err(v["error"].as_str().map_or_else(|| r.status_text(), String::from).into()) }
    }

    pub fn request(path: String, body: Option<Value>, cx: &App) -> Task<Result<Value, String>> {
        cx.spawn(async move |_| call(path, body).await.map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}"))))
    }

    #[derive(Clone)]
    pub struct Say(web_sys::WebSocket);

    impl Say {
        pub fn mic(&self, b: Vec<u8>) {
            let _ = self.0.send_with_u8_array(&[&[5], &b[..]].concat());
        }
    }

    pub struct Socket(web_sys::WebSocket, Vec<Box<dyn std::any::Any>>);

    impl Socket {
        pub fn open(path: &str, (n, tx): (u64, UnboundedSender<(u64, Ev)>)) -> Option<Socket> {
            let l = window().location();
            let (p, t) = (if l.protocol().ok()? == "https:" { "wss" } else { "ws" }, token());
            let t = if t.is_empty() { t } else { format!("&t={}", enc(&t)) };
            let ws = web_sys::WebSocket::new(&format!("{p}://{}{path}{t}", l.host().ok()?)).ok()?;
            ws.set_binary_type(web_sys::BinaryType::Arraybuffer);
            let tx2 = tx.clone();
            let msg = Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
                let _ = match e.data().dyn_into::<js_sys::ArrayBuffer>() {
                    Ok(b) => tx.unbounded_send((n, Ev::Packet(b))),
                    Err(s) => tx.unbounded_send((n, Ev::Text(s.as_string().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)))),
                };
            });
            ws.set_onmessage(Some(msg.as_ref().unchecked_ref()));
            let close = Closure::<dyn Fn()>::new(move || {
                let _ = tx2.unbounded_send((n, Ev::Closed));
            });
            ws.set_onclose(Some(close.as_ref().unchecked_ref()));
            Some(Socket(ws, vec![Box::new(msg), Box::new(close)]))
        }
        pub fn send(&self, v: &Value) {
            let _ = self.0.send_with_str(&v.to_string());
        }
        pub fn say(&self) -> Say {
            Say(self.0.clone())
        }
    }

    impl Drop for Socket {
        fn drop(&mut self) {
            self.0.set_onmessage(None);
            self.0.set_onclose(None);
            let _ = self.0.close();
            self.1.clear();
        }
    }
}

/// `enc`, undone
pub fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()).flatten() {
            Some(c) => (out.push(c), i += 3),
            None => (out.push(b[i]), i += 1),
        };
    }
    String::from_utf8_lossy(&out).into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_in_addresses() {
        assert_eq!(super::dec(&super::enc("iPhone 17 %é/2")), "iPhone 17 %é/2");
        assert_eq!(super::dec("a%2"), "a%2");
    }
}
