//! The app in a window that isn't shown, against a hub that isn't one: what a person clicks, and what the hub is asked
use super::*;
// (GPUI has a `test` too, which writes this one)
use core::prelude::v1::test;
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Mutex, OnceLock};

/// The requests that change something: path, body
static ASKED: Mutex<Vec<(String, Value)>> = Mutex::new(vec![]);

fn answer(path: &str) -> Value {
    let phone = |id: &str, model: &str, platform: &str, state: &str, installed: bool| json!({"id": id, "name": id, "model": model, "os": "iOS 27.2", "platform": platform, "installed": installed, "state": state, "screen": [1206, 2622], "pt": [402, 874], "build": "24B8117", "memory_mb": 900, "caps": ["simulate", "apps"]});
    match path.split('?').next().unwrap_or("") {
        "/api/me" => json!({"role": "control", "owner": true, "local": true}),
        "/api/phones" => json!({"phones": [phone("one", "iPhone 17 Pro", "ios", "off", true), phone("two", "Apple TV 4K", "tvos", "running", true), phone("three", "iPhone 17e", "ios", "off", false)]}),
        "/api/hub/state" => json!({"local": true, "account": true, "pools": true, "running": 1, "memory_mb": 900, "hub": {"appearance": "light"}, "update": {"version": "1", "check": true, "phase": "available", "release": {"tag": "v2"}}}),
        "/api/hub/pools" => json!([{"pool": "agents", "model": "iPhone 17 Pro", "free": 1, "cost_mb": 900, "room_for": 1, "members": [{"id": "p1", "phone": "p1", "phase": "Home", "ready": true, "state": "leased", "holder": "an agent", "expires_in_ms": 61000}]}]),
        "/api/limits" => json!({"owner": true, "config": {}, "settings": {}, "status": {"limits": {"max_devices": 2}, "usage": {"devices": 1, "mem_available_mb": 8000, "load1": 1, "nproc": 8}, "can_boot": true}}),
        "/api/hub/models" => json!([{"name": "iPhone 17 Pro", "id": "iPhone18,1", "platform": "ios", "platform_name": "iOS", "runtimes": [{"root": "/r", "label": "iOS 27.2", "present": true, "fits": true}]}, {"name": "Apple TV 4K", "id": "AppleTV14,1", "platform": "tvos", "platform_name": "tvOS", "runtimes": []}]),
        "/api/hub/settings" => json!({"hub": {"appearance": "light", "check_updates": true}, "update": {"supported": true, "version": "1", "channel": "stable", "phase": "current"}, "disk": {"free_gb": 100}, "gpu_helpers": 1}),
        "/api/hub/account" => json!({"terms": {"accepted": "2026-12-31", "text": "terms"}, "status": {"signed_in": false}}),
        "/api/urls" => json!({"available": {"tailscale": false, "cloudflared": true}, "tunnels": []}),
        "/api/hub/runtimes" => json!({"installed": [{"build": "24B8117", "title": "iOS 27.2", "scope": "", "devices": 2, "present": true, "root": "/r"}], "available": []}),
        "/api/hub/aot" => json!({"versions": [{"root": "/r", "label": "iOS 27.2"}], "root": "/r", "status": {"total": 10, "up_to_date": 4}, "progress": {}}),
        "/api/hub/develop" => json!({"xcode_major": 27, "swift_version": "6.4.4", "ready_sim": true, "tools": [], "pieces": [{"id": "swift", "title": "Swift", "state": "missing", "detail": "not installed (about 1.1 GB)"}]}),
        "/api/hub/setup" => json!({"checks": [{"name": "KVM", "level": "ok", "detail": "there"}], "darling": {"ready": true}, "ios": {"present": "24B8117", "build": "24B8117", "version": "27.2"}, "aot": {"built": true}, "applesim": {"ok": true}, "devices": 1, "tools": {"plan": {"packages": []}}}),
        "/api/links" => json!([]),
        "/api/mcp/sessions" => json!([]),
        "/oauth/request/r1" => json!({"client": "Claude", "scope": "mcp:devices", "redirect": "https://claude.ai/back"}),
        _ => json!({}),
    }
}

fn posted(path: &str) -> Value {
    match path {
        "/api/links" => json!({"role": "view", "phone": null, "token": "secret-token", "expires": 9e9, "urls": [{"kind": "local", "url": "http://127.0.0.1/?t=x"}]}),
        "/api/hub/account/login" => json!({"terms": {"accepted": "2026-12-31"}, "status": {"signed_in": false}, "run": {"last": "Contacting Apple…", "waiting": {"code": {"length": 6}}, "done": null}}),
        _ => json!({}),
    }
}

/// One hub for all the tests
fn hub() {
    static HUB: OnceLock<()> = OnceLock::new();
    HUB.get_or_init(|| {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        net::set_hub(format!("http://{}", l.local_addr().unwrap()), String::new());
        std::thread::spawn(move || for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let (mut r, mut line, mut len) = (BufReader::new(&s), String::new(), 0);
                r.read_line(&mut line).unwrap();
                let path = line.split(' ').nth(1).unwrap_or("").to_string();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if let Some(n) = h.to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    if h.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let v = if line.starts_with("POST") {
                    ASKED.lock().unwrap().push((path.clone(), serde_json::from_slice(&body).unwrap_or_default()));
                    posted(&path)
                } else {
                    answer(&path)
                }
                .to_string();
                let _ = write!(&s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{v}", v.len());
            });
        });
    });
}

fn asked(path: &str) -> Option<Value> {
    ASKED.lock().unwrap().iter().rev().find(|a| a.0 == path).map(|a| a.1.clone())
}

const SOON: Duration = Duration::from_secs(20);

/// The app opened at an address; there once its list is read
async fn open(at: &'static str, cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Hub>) {
    hub();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let mut app = None;
    let w = cx.add_window(|window, cx| {
        let h = cx.new(|cx| Hub::new(at, false, window, cx));
        app = Some(h.clone());
        root(h, window, cx)
    });
    let (w, app): (AnyWindowHandle, _) = (w.into(), app.unwrap());
    cx.simulate_window_resize(w, size(px(1440.), px(1000.)));
    let h = app.clone();
    cx.wait_for(w, SOON, move |_, cx| h.read(cx).loaded && h.read(cx).state.is_some()).await;
    (w, app)
}

/// Clicks what is there once it is there
async fn click(id: &'static str, w: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.wait_for(w, SOON, move |window, _| window.try_find(id).is_some()).await;
    cx.update_window(w, |_, window, cx| window.click(id, cx)).unwrap();
}

async fn wait_asked(path: &'static str, w: AnyWindowHandle, cx: &mut TestAppContext) -> Value {
    cx.wait_for(w, SOON, move |_, _| asked(path).is_some()).await;
    asked(path).unwrap()
}

#[gpui_kit::test]
async fn devices_are_started_and_opened(cx: &mut TestAppContext) {
    let (w, app) = open("", cx).await;
    // the installed one starts, the one whose version is missing gets it
    click("start one", w, cx).await;
    wait_asked("/api/phones/one/start", w, cx).await;
    click("get three", w, cx).await;
    assert_eq!(wait_asked("/api/hub/runtimes/fetch", w, cx).await["build"], "24B8117");
    click("release p1", w, cx).await;
    assert_eq!(wait_asked("/api/hub/pools/agents/release", w, cx).await["id"], "p1");
    // only those that run
    click("dev-running", w, cx).await;
    cx.wait_for(w, SOON, |window, _| window.try_find("start one").is_none() && window.try_find("stop two").is_some()).await;
    click("open two", w, cx).await;
    let a = app.clone();
    cx.wait_for(w, SOON, move |_, cx| a.read(cx).page.as_ref().is_some_and(|p| p.screen.read(cx).id == "two")).await;
}

#[gpui_kit::test]
async fn every_page_opens(cx: &mut TestAppContext) {
    let (w, app) = open("", cx).await;
    for (nav, there) in [("Develop", "dev-swift"), ("Versions", "ver-check"), ("Pre-translate", "aot-go"), ("Setup", "setup-again"), ("Settings", "acct-login"), ("Devices", "add")] {
        click(nav, w, cx).await;
        cx.wait_for(w, SOON, move |window, _| window.try_find(there).is_some()).await;
        let a = app.clone();
        cx.wait_for(w, SOON, move |_, cx| a.read(cx).pages.read(cx).at.title() == nav).await;
    }
}

#[gpui_kit::test]
async fn a_device_is_added(cx: &mut TestAppContext) {
    let (w, _) = open("", cx).await;
    click("add", w, cx).await;
    click("add-go", w, cx).await;
    assert_eq!(wait_asked("/api/hub/devices", w, cx).await, json!({"model": "iPhone 17 Pro", "runtime": "/r", "name": ""}));
}

#[gpui_kit::test]
async fn a_link_is_made(cx: &mut TestAppContext) {
    let (w, _) = open("", cx).await;
    click("Share", w, cx).await;
    click("make", w, cx).await;
    assert_eq!(wait_asked("/api/links", w, cx).await, json!({"phone": null, "role": "view", "ttl_s": 3600}));
}

#[gpui_kit::test]
async fn the_password_goes_once_and_is_forgotten(cx: &mut TestAppContext) {
    let (w, app) = open("#/settings", cx).await;
    click("acct-login", w, cx).await;
    let pages = app.read_with(cx, |a, _| a.pages.clone());
    cx.update_window(w, |_, window, cx| pages.update(cx, |p, cx| { p.fill("acct-id", "a@example.com", window, cx); p.fill("acct-pw", "not a real one", window, cx); cx.notify() })).unwrap();
    click("acct-login", w, cx).await;
    let v = wait_asked("/api/hub/account/login", w, cx).await;
    assert_eq!((&v["apple_id"], &v["password"]), (&json!("a@example.com"), &json!("not a real one")));
    pages.read_with(cx, |p, cx| assert_eq!(p.typed("acct-pw", cx), ""));
    // the code goes with its last digit
    cx.wait_for(w, SOON, |window, _| window.try_find("acct-verify").is_some()).await;
    cx.update_window(w, |_, window, cx| pages.update(cx, |p, cx| p.fill("acct-code", "123456", window, cx))).unwrap();
    click("acct-verify", w, cx).await;
    assert_eq!(wait_asked("/api/hub/account/code", w, cx).await["code"], "123456");
}

#[gpui_kit::test]
async fn an_agent_is_let_in(cx: &mut TestAppContext) {
    let (w, _) = open("#/oauth/r1", cx).await;
    click("allow", w, cx).await;
    assert_eq!(wait_asked("/oauth/approve", w, cx).await, json!({"id": "r1", "scope": "mcp:devices", "phone": null, "ttl_s": 604800}));
}
