//! Settings: the hub (appearance, open on start), the Apple Account, updates, limits, remote access, this computer
use super::*;
use gpui_kit::component::{Disableable, switch::Switch};

impl Pages {
    pub(super) fn settings(&mut self, window: &mut Window, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val("/api/hub/settings");
        if v.is_null() {
            return (vec![], vec![plain("Reading…", cx)]);
        }
        let (hs, u) = (&v["hub"], &v["update"]);
        let save = |k: &'static str| move |p: &mut Pages, v: &str, window: &mut Window, cx: &mut Cx| p.post("/api/hub/settings", json!({k: v}), "", window, cx);
        let flip = |k: &'static str| move |p: &mut Pages, on: &bool, window: &mut Window, cx: &mut Cx| p.post("/api/hub/settings", json!({k: on}), "", window, cx);
        let mut body = vec![section("Hub", vec![], vec![
            setting("Appearance", "System follows the desktop's light or dark setting", seg("set-look", &[("system", "System"), ("dark", "Dark"), ("light", "Light")], hs["appearance"].as_str().unwrap_or("system"), false, self.on(cx, save("appearance")))),
            setting("Open a device when it starts", "", Switch::new("set-open").small().checked(hs["open_on_start"] == true).on_click(cx.listener(flip("open_on_start")))),
        ], cx)];
        // the Apple Account: this machine's own window, or the owner on their tailnet
        let state = self.val("/api/hub/state");
        body.push(if state["account"] == true || state["local"] == true { self.account_section(window, cx) } else { section("Apple Account", vec![], vec![plain("On this machine or your tailnet only", cx)], cx) });
        // updates
        let (supported, phase, tag) = (u["supported"] == true, u["phase"].as_str().unwrap_or(""), text(&u["release"]["tag"]));
        let mut rows = vec![setting("Check for updates", if supported { "At start and every 6 hours" } else { "AppImage only" }, h_flex().gap_2().when(!supported, |d| d.child(badge("", "AppImage only"))).child(Switch::new("set-upd").small().checked(hs["check_updates"] == true).disabled(!supported).on_click(cx.listener(flip("check_updates")))))];
        if supported {
            rows.push(setting("Channel", "Pre-release adds test builds, which may break things", seg("set-chan", &[("stable", "Stable"), ("pre", "Pre-release")], u["channel"].as_str().unwrap_or("stable"), false, self.on(cx, save("channel")))));
        }
        let version = text(&u["version"]);
        let now = match phase { "checking" => format!("{version} · Checking…"), "current" => format!("{version} · Up to date"), "available" => format!("{version} · {tag} available"), "downloading" => format!("Downloading {tag}…"), "ready" => format!("{tag} ready · Restart to use"), _ => version };
        let upd = |what: &'static str| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.post(format!("/api/hub/update/{what}"), json!({}), "", window, cx);
        let what = match phase {
            "available" => main("upd-get", "download", format!("Update to {tag}")).tooltip("Replaces this AppImage; devices and data stay").on_click(cx.listener(upd("download"))),
            "ready" => main("upd-restart", "refresh-cw", format!("Restart for {tag}")).tooltip("Restarts x86Sim; running devices keep running").on_click(cx.listener(upd("restart"))),
            _ => button("upd-check", "refresh-cw", "Check").tooltip("Look for a newer release now").disabled(matches!(phase, "checking" | "downloading")).on_click(cx.listener(upd("check"))),
        };
        rows.push(setting("Version", "", h_flex().gap_2().child(muted(now, cx)).when(supported, |d| d.child(what))));
        if phase == "downloading" {
            rows.push(div().px_4().py_3().child(bar("upd-bar", u["progress"].as_f64())).into_any_element());
        }
        if let Some(e) = u["error"].as_str() {
            rows.push(div().px_4().py_3().child(wrong(e.to_string(), cx)).into_any_element());
        }
        body.push(section("Updates", vec![], rows, cx));
        body.extend(self.limits_section(window, cx));
        body.push(self.remote_access(cx));
        // this computer
        let (helpers, free) = (num(&v["gpu_helpers"]), num(&v["disk"]["free_gb"]));
        let mut rows = vec![
            setting("GPU helpers", "Metal on Vulkan (mtlvk); one may serve several devices", muted(if helpers > 0.0 { format!("{helpers} running") } else { "None running".into() }, cx)),
            setting("Disk use", &text(&v["disk"]["path"]), h_flex().gap_2().child(muted(if free >= 1000.0 { format!("{:.1} TB free", free / 1000.0) } else { format!("{} GB free", free.round()) }, cx))
                .child(button("measure", "hard-drive", if v["measuring"] == true { "Measuring…" } else { "Measure" }).tooltip("Size of each cache and device").disabled(v["measuring"] == true).on_click(cx.listener(|p, _, window, cx| p.post("/api/hub/measure", json!({}), "", window, cx))))),
        ];
        let sizes = all(&v["sizes"]);
        if !sizes.is_empty() {
            let max = sizes.iter().map(|s| num(&s["bytes"])).fold(1.0, f64::max);
            let (dim, track, fill) = (cx.theme().muted_foreground, cx.theme().muted, cx.theme().foreground);
            rows.push(v_flex().px_4().py_3().gap_2().children(sizes.iter().map(|s| {
                let b = num(&s["bytes"]);
                tip(h_flex().id(SharedString::from(format!("size {}", text(&s["path"])))), text(&s["path"])).gap_3().text_xs()
                    .child(div().w(px(160.)).truncate().font_weight(FontWeight::MEDIUM).child(text(&s["name"]))).child(div().w(px(110.)).truncate().text_color(dim).child(text(&s["what"])))
                    .child(div().flex_1().h_1p5().rounded_full().bg(track).child(div().h_1p5().rounded_full().bg(fill).w(relative((b / max).max(0.01) as f32)))).child(div().w(px(72.)).text_right().text_color(dim).child(gb(b)))
            })).into_any_element());
        }
        body.push(section("This computer", vec![], rows, cx));
        (vec![], body)
    }
}
