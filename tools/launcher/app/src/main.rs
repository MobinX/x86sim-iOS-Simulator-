//! `x86sim-app [--hub URL] [DEVICE | #/PAGE]`: the app on the desktop, against the hub running here (x86sim serve; core
//! share/app.rs starts both). A token the hub wants comes in $X86SIM_HUB_TOKEN.
#[cfg(not(target_family = "wasm"))]
fn main() {
    let mut a = std::env::args().skip(1);
    let (mut hub, mut at) = ("http://127.0.0.1:7380".to_string(), String::new());
    while let Some(x) = a.next() {
        if x == "--hub" { hub = a.next().unwrap_or(hub) } else { at = x }
    }
    x86sim_app::net::set_hub(hub, std::env::var("X86SIM_HUB_TOKEN").unwrap_or_default());
    x86sim_app::run(gpui_kit::application().with_assets(x86sim_app::assets::Icons), if at.is_empty() || at.starts_with('#') { at } else { format!("#/phone/{}", x86sim_app::net::enc(&at)) });
}

#[cfg(target_family = "wasm")]
fn main() {}
