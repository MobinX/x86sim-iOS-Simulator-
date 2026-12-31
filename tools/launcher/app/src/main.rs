//! `x86sim-app [--hub URL] [--token T] [DEVICE]`: the app on the desktop, against the hub running here (x86sim serve)
#[cfg(not(target_family = "wasm"))]
fn main() {
    let mut a = std::env::args().skip(1);
    let (mut hub, mut token, mut device) = ("http://127.0.0.1:7380".to_string(), String::new(), None);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--hub" => hub = a.next().unwrap_or(hub),
            "--token" => token = a.next().unwrap_or_default(),
            _ => device = Some(x),
        }
    }
    x86sim_app::net::set_hub(hub, token);
    x86sim_app::run(gpui_kit::application().with_assets(x86sim_app::assets::Icons), device, false);
}

#[cfg(target_family = "wasm")]
fn main() {}
