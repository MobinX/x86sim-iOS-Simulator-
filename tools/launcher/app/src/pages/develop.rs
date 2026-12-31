//! Develop: the toolchain that builds apps on Linux (core dev/), with Install / Update / Repair / Verify, Download Xcode,
//! and the setup job's progress and log
use super::*;
use gpui_kit::component::{Disableable, Selectable};

/// A toolchain piece's line, terse: the detail up to its first explanation, a size kept ("Not installed · 70 MB")
fn terse(d: &str) -> String {
    let d = d.trim();
    let mut head = match d.find("missing ") {
        Some(i) if d[..i].contains(": ") => d[i..].to_string(),
        _ => d[..[" (", "; ", ": "].iter().filter_map(|s| d.find(s)).min().unwrap_or(d.len())].trim().to_string(),
    };
    if let Some(i) = d.find("about ") {
        let size = d[i + 6..].split([',', ')', ';']).next().unwrap_or("").trim();
        if (size.ends_with(" MB") || size.ends_with(" GB")) && !head.contains(size) {
            head = format!("{head} · {size}");
        }
    }
    if ["not", "missing", "installed", "built", "only", "no", "commit"].contains(&head.split(' ').next().unwrap_or("")) {
        head = head[..1].to_uppercase() + &head[1..];
    }
    head
}

impl Pages {
    pub(super) fn job(&mut self, kind: &str, more: Value, window: &mut Window, cx: &mut Cx) {
        let mut b = json!({"kind": kind});
        if let (Some(b), Some(m)) = (b.as_object_mut(), more.as_object()) {
            b.extend(m.clone());
        }
        let said = format!("Setup started: {kind}");
        self.send("/api/hub/develop/start", b, window, cx, move |p, _, window, cx| {
            p.set("dev-log", true, cx);
            toast(said, window, cx);
        });
    }

    pub(super) fn build_sdk(&mut self, window: &mut Window, cx: &mut Cx) {
        let x = self.typed("xip", cx);
        if !x.is_empty() {
            self.job("sdk", json!({"xip": x}), window, cx);
        }
    }

    pub(super) fn develop(&mut self, window: &mut Window, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val(&format!("/api/hub/develop{}", if self.is("dev-log") { "?log=1" } else { "" }));
        let v = if v.is_null() { self.val("/api/hub/develop") } else { v };
        let again = button("dev-again", "refresh-cw", "Check again").on_click(cx.listener(|p, _, _, cx| { p.again("/api/hub/develop"); cx.notify() })).into_any_element();
        if v.is_null() {
            return (vec![again], vec![plain("Checking the toolchain…", cx)]);
        }
        let job = &v["job"];
        let busy = job["running"] == true;
        let (xcode, swift) = (num(&v["xcode_major"]) as u64, text(&v["swift_version"]));
        let extra: Vec<String> = all(&v["tools"]).iter().map(text).collect();
        let xip = self.field("xip", "/path/to/Xcode_27.xip", &text(&v["xip"]), window, cx);
        let no_xip = self.typed("xip", cx).is_empty();
        let start = |kind: String| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.job(&kind, json!({}), window, cx);
        let get_xcode = move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| Pages::dialog(Route::Xcode(xcode), format!("Download Xcode {xcode}"), 560., p.hub.clone(), window, cx);
        let mut rows = vec![];
        for x in all(&v["pieces"]) {
            let (id, state, detail, fix) = (text(&x["id"]), text(&x["state"]), text(&x["detail"]), text(&x["fix"]));
            let (word, tone) = match state.as_str() { "ok" => ("Ready", "success"), "warn" => ("Optional", "warning"), "stale" => ("Update", "warning"), _ => ("Needed", "error") };
            let line = terse(&detail);
            let mut r = Row::new(match id.as_str() { "packages" => "terminal", "swift" => "code", "xtool" | "swiftbuild" => "hammer", "sdk" | "sysroot" => "apple", "cocoapods" | "programs" => "package", "tools" => "wrench", _ => "smartphone" }, text(&x["title"]), line.clone())
                .about(if line == detail { String::new() } else { detail }).tail(badge(tone, word));
            let ok = state == "ok";
            let install = if state == "stale" { "Update" } else { "Install" };
            // what installs it: the job, its button, what it takes
            let todo: Option<(&str, &str, String)> = match id.as_str() {
                "swift" if matches!(state.as_str(), "missing" | "stale") => Some(("swift", install, format!("Swift {swift} from swift.org · 1.1 GB"))),
                "xtool" if !ok => Some(("xtool", if state == "missing" { "Install" } else { "Update" }, "xtool, rcodesign, ipsw, pymobiledevice3 · about 7 min".into())),
                "sysroot" if !ok => Some(("toolchain", "Install", "From an iPhone or Apple's iOS update · about 7 GB while it builds".into())),
                "cocoapods" if !ok => Some(("cocoapods", install, "Ruby and CocoaPods · 70 MB".into())),
                "tools" => Some(("repair", "Update", "Refresh tool files · may require a download".into())),
                "swiftbuild" if !ok => Some(("swiftbuild", "Install", "Swift Build for Xcode projects · 220 MB".into())),
                i if !ok && extra.iter().any(|t| t == i) => Some((i, install, String::new())),
                _ => None,
            };
            if !busy {
                if let Some((kind, label, about)) = todo {
                    r = r.tail(made(!ok && state != "warn", format!("dev-{id}"), if label == "Update" { "refresh-cw" } else { "download" }, label).when(!about.is_empty(), |b| b.tooltip(about)).on_click(cx.listener(start(kind.to_string()))));
                } else if id == "device" && !ok && fix.contains("account login") {
                    r = r.tail(button("dev-signin", "log-in", "Sign in").tooltip("Settings › Apple Account").on_click(cx.listener(|p, _, window, cx| p.go(Route::Settings, window, cx))));
                } else if id == "programs" && state == "warn" {
                    r = r.tail(button("dev-programs", "package", "Install").tooltip("Setup › This computer").on_click(cx.listener(|p, _, window, cx| p.go(Route::Setup, window, cx))));
                } else if id == "packages" && state == "missing" {
                    r = r.tail(button("dev-packages", "copy", "Copy command").tooltip(fix.clone()).on_click(move |_, window, cx| copy(fix.clone(), window, cx)));
                }
            }
            if id == "sdk" && !ok {
                r = r.below(h_flex().gap_2().child(div().flex_1().child(text_input(&xip))).child(Button::new("dev-sdk").small().primary().label("Build SDK").tooltip("From Xcode's .xip on this machine · about 3 GB").disabled(no_xip || busy).on_click(cx.listener(|p, _, window, cx| p.build_sdk(window, cx)))));
            }
            rows.push(r.show(cx));
        }
        let tools = vec![
            button("dev-xcode", "download", "Download Xcode").tooltip(format!("Xcode {xcode} from Apple, then its SDK · signs in first when needed")).disabled(busy).on_click(cx.listener(get_xcode)).into_any_element(),
            button("dev-verify", "circle-check", "Verify").tooltip("Build a new app end to end").disabled(busy || v["ready_sim"] != true).on_click(cx.listener(start("verify".into()))).into_any_element(),
            button("dev-repair", "wrench", "Repair").tooltip("Refresh tool files and re-register the SDK · may require a download").disabled(busy).on_click(cx.listener(start("repair".into()))).into_any_element(),
        ];
        let mut body = vec![section("Toolchain", tools, rows, cx)];
        if job.is_object() {
            let (kind, rc) = (text(&job["kind"]), job["rc"].as_i64());
            let title = if busy { format!("Installing: {kind}") } else if rc == Some(0) { format!("Finished: {kind}") } else { format!("Stopped: {kind} · exit {}", rc.unwrap_or(-1)) };
            let (step, last) = (text(&job["step"]), text(&job["last"]).trim_matches(|c| c == '=' || c == ' ').to_string());
            let logged = self.is("dev-log");
            let mut r = Row::new(if busy { "hourglass" } else { "terminal" }, title, if step.is_empty() || step == last { last } else { format!("{step} · {last}") });
            if busy {
                r = r.tail(button("dev-cancel", "x", "Cancel").on_click(cx.listener(|p, _, window, cx| p.post("/api/hub/develop/cancel", json!({}), "", window, cx)))).below(bar("dev-bar", Some(num(&job["progress"]).max(0.03))));
            }
            if v["sign_in_expired"] == true {
                r = r.tail(main("dev-relogin", "log-in", "Sign in again").tooltip("Signs in, then downloads again").on_click(cx.listener(get_xcode)));
            }
            r = r.tail(Button::new("dev-log").small().outline().label(if logged { "Hide log" } else { "Show log" }).selected(logged).on_click(cx.listener(move |p, _, _, cx| p.set("dev-log", !logged, cx))));
            if logged {
                // a line redrawn in place (a download's counter) counts once
                let log = text(&v["log"]);
                let lines: Vec<&str> = log.lines().map(|l| l.rsplit('\r').find(|s| !s.trim().is_empty()).unwrap_or("")).collect();
                let shown = lines[lines.len().saturating_sub(200)..].join("\n");
                r = r.below(div().id("dev-log-box").max_h(px(280.)).overflow_y_scroll().p_3().rounded_md().bg(cx.theme().muted).text_size(px(11.)).child(shown));
            }
            body.push(section("", vec![], vec![r.show(cx)], cx));
        }
        (vec![again], body)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn terse_keeps_the_size() {
        assert_eq!(super::terse("not installed (about 70 MB, from rubygems.org)"), "Not installed · 70 MB");
        assert_eq!(super::terse("Swift 6.4.4"), "Swift 6.4.4");
    }
}
