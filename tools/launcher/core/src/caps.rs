//! What a device can do, by groups of commands: the CLI, the MCP server and the hub ask here instead of testing for
//! the kind of device in each command. A simulator device can do them all (what its platform has not, a watch's
//! Safari, the commands say themselves); a retail device (crate::retail) the groups its guest parts serve so far
//! (crate::retail::guest; docs/RETAIL.md "Parity" lists every command). A command of a group the device has not
//! fails at once, saying so ([`check_command`], [`check_tool`]), instead of waiting for a part that is not there.
use crate::instance::Instance;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cap {
    /// launch, terminate, openurl, listapps, appinfo, get_app_container, uninstall, pidof (host/openurl in the device)
    Apps,
    /// spawn: a program in the device, its output and exit status (host/openurl)
    Spawn,
    /// the device's settings and services through host/openurl: ui, status_bar, locale, timezone, pasteboard,
    /// keychain, privacy, push, location, addmedia, env
    Settings,
    /// the screen as elements: snapshot, find, element targets, fill, wait-for, expect, set-value, ax-* (host/simax)
    Ax,
    /// network capture and mock answers (host/simnet)
    Network,
    /// Web Inspector (webinspectord's socket, which libsimshim moves to the host)
    WebInspector,
    /// what of iOS it runs: its switches and presets (crate::features)
    Switches,
    /// the added features and their commands: motion, camera, bgtask, nfc, haptics, arkit, bluetooth (libsimshim's
    /// per-feature libraries, host stand-ins of the simulator's)
    Features,
    /// the device's clock at another speed (clock, catchup: the simulator's translator slows every clock in it)
    Clock,
    /// what Apple's Simulator menus do beyond touches, keys and buttons: shake, rotate, orientation, biometric,
    /// gamepad, memory warning, the software keyboard toggle (host/simhid)
    Simulate,
    /// os_log: log stream / show, an app's logs
    Log,
    /// LLDB and the CPU profiler (the simulator's translator, libarm64jit)
    Debug,
    /// XCTest (x86sim test, xcresulttool: the simulator runtime's xctest)
    Tests,
    /// CoreSimulator's watch pairing
    Pairing,
}

pub const ALL: [Cap; 14] = [Cap::Apps, Cap::Spawn, Cap::Settings, Cap::Ax, Cap::Network, Cap::WebInspector, Cap::Switches, Cap::Features, Cap::Clock, Cap::Simulate, Cap::Log, Cap::Debug, Cap::Tests, Cap::Pairing];

impl Cap {
    pub fn name(self) -> &'static str {
        match self {
            Cap::Apps => "apps",
            Cap::Spawn => "spawn",
            Cap::Settings => "settings",
            Cap::Ax => "ax",
            Cap::Network => "network",
            Cap::WebInspector => "web_inspector",
            Cap::Switches => "switches",
            Cap::Features => "features",
            Cap::Clock => "clock",
            Cap::Simulate => "simulate",
            Cap::Log => "log",
            Cap::Debug => "debug",
            Cap::Tests => "tests",
            Cap::Pairing => "pairing",
        }
    }

    /// Why a retail device has it not: None, it has it
    fn retail_lacks(self) -> Option<&'static str> {
        match self {
            Cap::Tests if crate::retail::devimage::layer().is_some() => None,
            Cap::Tests => Some("XCTest needs Apple's developer image, which x86Sim takes from your Xcode (x86sim account download-xcode, or x86sim ctl xip applesim Xcode.xip)"),
            _ => None,
        }
    }
}

/// Why a retail device cannot do this command or MCP tool of a group it has: None when it can
fn retail_lacks_command(c: &str) -> Option<&'static str> {
    match c {
        "getenv" => Some("it reads launchd_sim's environment; a real iOS has no launchd_sim"),
        "logverbose" => Some("it is CoreSimulator's own logging; ikernel's: X86SIM_RETAIL_ARGS=\"--log ...\""),
        "xcresulttool" => Some("Apple's xcresulttool is a simulator's program: a booted simulator reads a retail device's result bundles too"),
        _ => None,
    }
}

/// Why `inst` cannot do `cap`: None when it can
pub fn lacks(inst: &Instance, cap: Cap) -> Option<&'static str> {
    inst.retail.as_ref()?;
    let built = |part: &str| crate::retail::guest::built(&inst.dir, part);
    let mac = inst.platform == "macos";
    match cap {
        Cap::Log if mac && built("openurl") => None, // (macOS has its own /usr/bin/log)
        // x86Sim's guest parts (retail::guest): an iPhone's or iPad's root has them all, the other
        // devices' some
        Cap::Apps | Cap::Spawn | Cap::Settings if !built("openurl") => Some("x86Sim's part for the app commands (host/openurl) is not built for this system"),
        Cap::Ax if mac && built("macax") => None,
        Cap::Ax if !built("libsimax.dylib") => Some("x86Sim's screen reader (host/simax) is not built for this system"),
        Cap::Network if !built("libsimnet.dylib") => Some("x86Sim's network capture (host/simnet) is not built for this system"),
        Cap::Debug if !crate::retail::guest::serves(&inst.dir) => Some("the debugger was not tried with this system"),
        Cap::Log if !built("log") => Some("x86Sim's reader of the system log (host/oslog) is not built for this system"),
        Cap::WebInspector | Cap::Features | Cap::Tests if !crate::retail::guest::phone(&inst.dir) => Some("x86Sim's part for it is built for an iPhone and iPad only"),
        Cap::Switches if !crate::retail::guest::phone(&inst.dir) => Some("the switches are an iPhone's and an iPad's"),
        Cap::Pairing if inst.platform != "watchos" && !inst.model_id.starts_with("iPhone") => Some("an iPhone and an Apple Watch pair"),
        Cap::Pairing if !built("libsimpair.dylib") => Some("x86Sim's part for pairs (host/simpair) is not built for this system"),
        // turning, the App Switcher and the on-screen keyboard: an iPhone's or iPad's
        Cap::Simulate if !crate::retail::guest::phone(&inst.dir) => Some("turning the device, its App Switcher and on-screen keyboard are an iPhone's and an iPad's"),
        _ => cap.retail_lacks(),
    }
}

/// What `inst` can do, by name (the hub's page shows a panel for each)
pub fn of(inst: &Instance) -> Vec<&'static str> {
    ALL.iter().filter(|&&c| lacks(inst, c).is_none()).map(|c| c.name()).collect()
}

fn refuse(inst: &Instance, what: &str, name: &str, cap: Option<Cap>) -> anyhow::Result<()> {
    // (a simulator's iPhone has no trackpad either: SimulatorHID makes one for an iPad)
    let mac = inst.platform == "macos";
    let model = |c: &str| match c {
        "trackpad" if !inst.model_id.starts_with("iPad") => Some("a trackpad is an iPad's"),
        "push" | "sim_push" if mac => Some("macOS's usernoted takes an app's notification only from a program signed as that app or entitled for its bundle id by name (the simulator's way in does not lift that on a Mac)"),
        "status_bar" | "statusbar" | "sim_status_bar" if mac => Some("a Mac has a menu bar, not a status bar"),
        "documents" | "sim_documents" if mac => Some("they are the Files app's storage, and a Mac has no Files app: its user's folders are Finder's"),
        _ => None,
    };
    match cap.and_then(|c| lacks(inst, c)).or_else(|| inst.retail.as_ref().and_then(|_| retail_lacks_command(name).or_else(|| model(name)))) {
        None => Ok(()),
        Some(why) => Err(crate::exit::fail(3, format!("{what}: not on a retail device yet ({}: {why}; docs/RETAIL.md \"Parity\")", inst.name))),
    }
}

/// The group of an x86sim command (its first word and arguments), when it needs one
pub fn of_command(c: &str, a: &[String]) -> Option<Cap> {
    let first = a.first().map(String::as_str).unwrap_or("");
    let num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-');
    Some(match c {
        "launch" | "terminate" | "openurl" | "listapps" | "appinfo" | "get_app_container" | "uninstall" | "pidof" | "app" | "install_app_data" => Cap::Apps,
        "spawn" => Cap::Spawn,
        "ui" | "status_bar" | "pbcopy" | "pbpaste" | "pbsync" | "keychain" | "locale" | "timezone" | "privacy" | "push" | "location" | "addmedia" | "env" | "documents" => Cap::Settings,
        "snapshot" | "find" | "long-press" | "fill" | "drag" | "set-value" | "scroll" | "scroll-to" | "wait-for" | "expect" | "app-state" | "ax-inspect" | "ax-audit" | "ax-action" | "flow" | "walk" => Cap::Ax,
        // with plain numbers: framebuffer pixels, the panel link's; else elements or snapshot points
        "tap" | "swipe" if !(a.len() >= 2 && num(first) && num(&a[1])) && !(c == "swipe" && matches!(first, "up" | "down" | "left" | "right" | "home" | "back")) => Cap::Ax,
        "type" if a.iter().any(|x| x == "--into") => Cap::Ax,
        "screenshot" if a.iter().any(|x| x.starts_with("--marks") || x == "--target") => Cap::Ax,
        "net" => Cap::Network,
        "inspect" => Cap::WebInspector,
        "motion" | "camera" | "bgtask" | "nfc" | "haptics" | "arkit" | "bluetooth" => Cap::Features,
        // (the slowed clock is ikernel's on every device, the switches an iPhone's and an iPad's)
        "features" if matches!(first, "set" | "get") && a.get(1).is_some_and(|f| f == "clock") => Cap::Clock,
        "features" => Cap::Switches,
        "clock" | "catchup" => Cap::Clock,
        "shake" | "rotate" | "orientation" | "memwarn" | "biometric" | "gamepad" | "keyboard" | "appswitcher" | "standby" | "trackpad" => Cap::Simulate,
        // (--app: the app's os_log through libsimshim's formatter, as on a simulator)
        "log" if !a.iter().any(|x| x == "--app") => Cap::Log,
        "debug" | "profile" => Cap::Debug,
        "test" | "xcresulttool" => Cap::Tests,
        // (saved, pool and pair name their devices themselves, and check them: pairs::can_pair)
        _ => return None,
    })
}

/// A command the configured device cannot do: its error
pub fn check_command(c: &str, a: &[String], dev: &std::path::Path) -> anyhow::Result<()> {
    let cap = of_command(c, a);
    if (cap.is_none() && retail_lacks_command(c).is_none()) || !crate::retail::is_retail(dev) {
        return Ok(());
    }
    refuse(&crate::instance::load(dev), &format!("x86sim {c}"), c, cap)
}

/// The group of an MCP tool, when it needs one
pub fn of_tool(name: &str) -> Option<Cap> {
    Some(match name {
        "app_launch" | "app_terminate" | "app_list" | "app_uninstall" | "open_url" | "sim_appinfo" | "sim_install_app_data" => Cap::Apps,
        "sim_ui" | "sim_status_bar" | "sim_pasteboard" | "sim_keychain_reset" | "sim_locale" | "sim_timezone" | "sim_privacy" | "sim_push" | "sim_location" | "sim_addmedia" | "sim_env" | "sim_documents" => Cap::Settings,
        "snapshot" | "tap" | "long_press" | "type" | "fill" | "drag" | "set_value" | "scroll" | "scroll_to" | "wait_for" | "expect" | "app_state" | "ax_inspect" | "ax_audit" | "ax_action" | "flow_run" | "flow_record" | "flow_shrink" => Cap::Ax,
        "net_capture" | "net_log" | "net_mock" | "net_request" => Cap::Network,
        "web_console" | "web_dom" | "web_eval" | "web_network" | "web_targets" => Cap::WebInspector,
        "features_list" | "feature_get" | "feature_set" | "features_preset" => Cap::Switches,
        "sim_shake" | "sim_orientation" | "sim_memory_warning" | "sim_biometric" | "sim_gamepad" | "sim_keyboard" => Cap::Simulate,
        "debug_start" | "debug_command" | "debug_stop" | "profile_start" | "profile_stop" => Cap::Debug,
        "xctest_run" => Cap::Tests,
        "sim_pair" | "sim_unpair" | "sim_pair_activate" | "sim_pair_set" => Cap::Pairing,
        _ => return None,
    })
}

/// An MCP tool the device cannot do: its error
pub fn check_tool(name: &str, inst: &Instance) -> anyhow::Result<()> {
    match of_tool(name) {
        Some(cap) => refuse(inst, name, name, Some(cap)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_by_their_arguments() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        // framebuffer pixels, directions and keys go over a retail device's panel link; elements need the reader
        assert_eq!(of_command("tap", &v("100 200")), None);
        assert_eq!(of_command("tap", &v("General")), Some(Cap::Ax));
        assert_eq!(of_command("swipe", &v("up")), None);
        assert_eq!(of_command("type", &v("hello")), None);
        assert_eq!(of_command("log", &v("stream --app com.example")), None);
        assert_eq!(of_command("log", &v("show --last 5m")), Some(Cap::Log));
        assert_eq!(of_command("type", &v("hello --into id:name")), Some(Cap::Ax));
        assert_eq!(of_command("device", &v("list")), None);
        assert_eq!(of_command("features", &v("set clock on")), Some(Cap::Clock));
        assert_eq!(of_command("features", &v("set camera on")), Some(Cap::Switches));
        // (a Watch's, which has the rest of that group not)
        assert_eq!(of_command("gesture", &v("doubletap")), None);
    }

    /// A retail device has the simulate group, but refuses its commands the panel link cannot do yet, CLI and MCP alike
    #[test]
    fn a_retail_device_refuses_some_of_the_simulate_group() {
        for c in ["rotate", "orientation", "appswitcher", "keyboard", "memwarn", "shake", "biometric", "gamepad", "standby", "trackpad", "sim_orientation", "sim_keyboard", "sim_memory_warning", "sim_shake", "sim_biometric"] {
            assert_eq!(retail_lacks_command(c), None, "{c}");
        }
        for c in ["getenv", "logverbose"] {
            assert!(retail_lacks_command(c).is_some(), "{c}");
        }
    }

    #[test]
    fn a_retail_mac_has_the_app_commands_and_the_reader() {
        let t = crate::dev::testutil::tmp("caps-retail-mac");
        std::fs::write(t.join(crate::retail::MARKER), r#"{"firmware": "MacBookAir10-1_27.3.1_26C91"}"#).unwrap();
        let mac = crate::instance::load(&t);
        for c in [Cap::Apps, Cap::Spawn, Cap::Settings, Cap::Log, Cap::Ax] {
            assert_eq!(lacks(&mac, c), None, "{c:?}");
        }
        for c in [Cap::Network, Cap::Debug, Cap::Switches, Cap::Simulate] {
            assert!(lacks(&mac, c).is_some(), "{c:?}");
        }
        // of the settings, what a Mac has not
        assert!(check_tool("sim_pasteboard", &mac).is_ok() && check_tool("sim_ui", &mac).is_ok());
        for t in ["sim_push", "sim_status_bar", "sim_documents"] {
            assert!(check_tool(t, &mac).is_err(), "{t}");
        }
        std::fs::remove_dir_all(t).unwrap();
    }
}
