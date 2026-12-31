//! `x86sim open` (and the app menu entry, and the AppImage with no command): the hub (x86sim serve, started when it is
//! not running) in the desktop app (tools/launcher/app, beside this program), a window of its own.
//!
//! Without the app, where it can't start (no GPU driver it can use) and with --browser: the same app in a browser. Best in
//! a Chromium-family browser's app window (`--app=URL`) with a profile of its own: no tabs, no address bar, and the browser
//! keeps no shortcut of its own there, so Ctrl+W, Ctrl+T, Ctrl+N, F5, F11 and the like reach the device's screen (measured
//! with xdotool, tests/hub-latency/keys.sh; in a normal tab Ctrl+T and Ctrl+W stay the browser's). Keys the desktop itself
//! takes (Super, the compositor's bindings) stay the desktop's. Else in the default browser (xdg-open).
//!
//! X86SIM_BROWSER names the browser to use (a path or a command name), and that a browser is wanted.
use anyhow::{Context, Result};
use std::path::PathBuf;

/// Browsers whose `--app` window gives the page every key (in this order)
const CHROMIUMS: [&str; 8] = ["chromium", "chromium-browser", "google-chrome-stable", "google-chrome", "brave", "brave-browser", "microsoft-edge-stable", "vivaldi-stable"];

fn on_path(cmd: &str) -> Option<PathBuf> {
    if cmd.contains('/') {
        return Some(PathBuf::from(cmd)).filter(|p| p.is_file());
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(cmd)).find(|p| p.is_file()))
}

/// The browser for the app window: X86SIM_BROWSER, else the first Chromium-family one installed
pub fn browser() -> Option<PathBuf> {
    if let Some(b) = std::env::var("X86SIM_BROWSER").ok().filter(|b| !b.is_empty()) {
        return on_path(&b);
    }
    CHROMIUMS.iter().find_map(|c| on_path(c))
}

/// The address of a route's page: "" (devices), "versions", "aot", "settings", "setup", "develop", or a device
fn url(st: &super::State, route: &str) -> String {
    // a server that wants a token even here (--require-token): the control link
    let base = if st.require_token { super::share_urls(st, super::Role::Control, None).into_iter().find(|(k, _, _)| k == "local").map(|(_, _, u)| u).unwrap_or(st.local_url.clone()) } else { st.local_url.clone() };
    let base = base.replace("://0.0.0.0:", "://127.0.0.1:");
    if route.is_empty() { base } else { format!("{base}#/{route}") }
}

/// The desktop app: beside this program, a checkout's in its own target directory
fn desktop() -> Option<PathBuf> {
    let here = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [here.join("x86sim-app"), here.join("../../app/target/release/x86sim-app")].into_iter().find(|p| p.is_file())
}

/// Starts the desktop app on `url`; false when it ended at once (it found no GPU driver or no display)
fn open_desktop(app: &std::path::Path, url: &str) -> Result<bool> {
    let (page, route) = url.split_once('#').unwrap_or((url, ""));
    let (hub, token) = page.split_once("?t=").unwrap_or((page, ""));
    let mut c = std::process::Command::new(app);
    // (the token not on the command line, where every user of this machine could read it)
    c.args(["--hub", hub.trim_end_matches('/')]).env("X86SIM_HUB_TOKEN", token);
    if !route.is_empty() {
        c.arg(format!("#{route}"));
    }
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    own_session(&mut c);
    let mut child = c.spawn().with_context(|| format!("starting {}", app.display()))?;
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Some(end) = child.try_wait()? {
            return Ok(end.success());
        }
    }
    Ok(true)
}

/// Starts the hub when it is not running, then opens `route` in the desktop app or a browser; returns what it opened
pub fn open(route: &str, browser_wanted: bool) -> Result<String> {
    let st = match super::status() {
        Some(st) => st,
        None => super::start(&super::Options::default()).context("starting the hub (x86sim serve)")?,
    };
    let u = url(&st, route);
    let display = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    let named = std::env::var_os("X86SIM_BROWSER").is_some_and(|b| !b.is_empty());
    if let Some(app) = desktop().filter(|_| display && !browser_wanted && !named) {
        if open_desktop(&app, &u)? {
            return Ok("opened the app".into());
        }
        eprintln!("x86sim: the desktop app can't run here: a browser instead ({} says why)", app.display());
    }
    let profile = data_dir().join("app-window");
    let _ = std::fs::create_dir_all(&profile);
    if let Some(b) = browser() {
        let mut c = std::process::Command::new(&b);
        c.arg(format!("--app={u}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--class=x86sim", "--name=x86sim", "--no-first-run", "--no-default-browser-check", "--window-size=1360,880"]);
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            c.arg("--ozone-platform-hint=auto");
        }
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        detach(&mut c).with_context(|| format!("starting {}", b.display()))?;
        return Ok(format!("opened {u} in an app window ({})", b.file_name().unwrap_or_default().to_string_lossy()));
    }
    let mut c = std::process::Command::new("xdg-open");
    c.arg(&u).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    detach(&mut c).context("xdg-open")?;
    Ok(format!("opened {u} in the default browser (no Chromium-family browser for an app window; X86SIM_BROWSER names one)"))
}

/// Its own session, so the window outlives this command (and the terminal it ran in)
fn own_session(c: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

fn detach(c: &mut std::process::Command) -> std::io::Result<()> {
    own_session(c);
    let mut child = c.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share")).join("x86sim")
}
