//! Links to the hub or a device: a new one (what it may do, how long, its addresses, or how an AI agent takes it), the
//! agents connected, the links made; Settings › Remote access (the tunnels); an agent's sign-in that waits for the owner
//! (core share/mcphttp/oauth.rs)
use super::*;
use gpui_kit::component::{Disableable, switch::Switch};

const ROLES: [(&str, &str); 4] = [("view", "Watch only"), ("control", "Watch and drive"), ("agent-devices", "AI agent: devices"), ("agent", "AI agent: everything")];
const TTLS: [(&str, &str); 5] = [("900", "15 min"), ("3600", "1 hour"), ("28800", "8 hours"), ("86400", "1 day"), ("604800", "1 week")];

fn items(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

fn role(r: &str) -> String {
    ROLES.iter().find(|x| x.0 == r).map_or("Watch only", |x| x.1).to_string()
}

/// The address others reach, this machine's when there is no other
fn best(made: &Value) -> String {
    let u = all(&made["urls"]);
    u.iter().find(|x| x["kind"] != "local").or(u.first()).map(|x| text(&x["url"])).unwrap_or_default()
}

/// The MCP clients a new agent link can be added to: id, name, where the snippet goes, the snippet
fn clients(url: &str, tok: &str) -> Vec<(&'static str, &'static str, &'static str, String)> {
    let auth = format!("Bearer {tok}");
    let pretty = |v: Value| serde_json::to_string_pretty(&v).unwrap_or_default();
    let headers = json!({"Authorization": auth});
    vec![
        ("claude", "Claude Code", "Terminal", format!("claude mcp add --transport http x86sim {url} --header \"Authorization: {auth}\"")),
        ("codex", "Codex", "~/.codex/config.toml", format!("[mcp_servers.x86sim]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"{auth}\" }}")),
        ("gemini", "Gemini CLI", "Terminal", format!("gemini mcp add --transport http x86sim {url} --header \"Authorization: {auth}\"")),
        ("cursor", "Cursor", "~/.cursor/mcp.json", pretty(json!({"mcpServers": {"x86sim": {"url": url, "headers": headers}}}))),
        ("vscode", "VS Code", "Terminal", format!("code --add-mcp '{}'", json!({"name": "x86sim", "type": "http", "url": url, "headers": headers}))),
        ("windsurf", "Windsurf", "~/.codeium/windsurf/mcp_config.json", pretty(json!({"mcpServers": {"x86sim": {"serverUrl": url, "headers": headers}}}))),
        ("zed", "Zed", "~/.config/zed/settings.json", pretty(json!({"context_servers": {"x86sim": {"url": url, "headers": headers}}}))),
        ("cline", "Cline", "cline_mcp_settings.json", pretty(json!({"mcpServers": {"x86sim": {"type": "streamableHttp", "url": url, "headers": headers}}}))),
        ("opencode", "opencode", "opencode.json", pretty(json!({"$schema": "https://opencode.ai/config.json", "mcp": {"x86sim": {"type": "remote", "url": url, "headers": headers}}}))),
        ("desktop", "Claude Desktop", "claude_desktop_config.json", pretty(json!({"mcpServers": {"x86sim": {"command": "npx", "args": ["-y", "mcp-remote", url, "--header", format!("Authorization: {auth}")]}}}))),
    ]
}

impl Pages {
    /// What is chosen for `k`, `or` until then
    fn or(&self, k: &str, or: &str) -> String {
        self.chosen.get(k).cloned().unwrap_or_else(|| or.into())
    }

    fn name_of(&self, id: &Value, cx: &App) -> String {
        let Some(id) = id.as_str() else { return "Every device".into() };
        self.hub.upgrade().and_then(|h| h.read(cx).phones.iter().find(|p| p.id == id).map(|p| p.name.clone())).unwrap_or(id.into())
    }

    fn device_items(&self, cx: &App) -> Vec<(String, String)> {
        let phones = self.hub.upgrade().map(|h| h.read(cx).phones.clone()).unwrap_or_default();
        std::iter::once((String::new(), "Every device".into())).chain(phones.into_iter().map(|p| { let l = match &p.pair { Some(pr) => format!("{} + {}", p.name, pr.peer_name), None => p.name.clone() }; (p.id, l) })).collect()
    }

    fn make_link(&mut self, of: Option<String>, window: &mut Window, cx: &mut Cx) {
        let (role, dev) = (self.or("role", "view"), self.or("share-dev", &of.unwrap_or_default()));
        // a full agent link is for every device
        let phone = if dev.is_empty() || role == "agent" { Value::Null } else { json!(dev) };
        let ttl = self.or("ttl", "3600").parse::<u64>().unwrap_or(3600);
        self.qr = None;
        self.send("/api/links", json!({"phone": phone, "role": role, "ttl_s": ttl}), window, cx, |p, made, _, cx| {
            let t = net::file(format!("/api/qr.svg?text={}", net::enc(&best(&made))), cx);
            p.data.insert("made".into(), Rc::new(made));
            cx.spawn(async move |this, cx| {
                let r = t.await;
                let _ = this.update(cx, |p, cx| { p.qr = r.ok().map(|b| Arc::new(Image::from_bytes(ImageFormat::Svg, b))); cx.notify() });
            })
            .detach();
        });
    }

    pub(super) fn sharing(&mut self, of: Option<String>, cx: &mut Cx) -> Vec<AnyElement> {
        let (r, dev, ttl) = (self.or("role", "view"), self.or("share-dev", of.as_deref().unwrap_or("")), self.or("ttl", "3600"));
        let making = self.sending("/api/links");
        let every = r == "agent";
        let mut v = vec![v_flex().gap_3()
            .child(h_flex().items_end().flex_wrap().gap_3()
                .child(field("Access", "", pick("role", items(&ROLES), &r, "", false, self.chooses("role", cx))))
                .child(field("Device", "", pick("share-dev", self.device_items(cx), if every { "" } else { &dev }, "", every, self.chooses("share-dev", cx))))
                .child(field("Expires", "", pick("ttl", items(&TTLS), &ttl, "", false, self.chooses("ttl", cx))))
                .child(div().flex_1())
                .child(main("make", "link", if making { "Making…" } else { "Make link" }).disabled(making).on_click(cx.listener(move |p, _, window, cx| p.make_link(of.clone(), window, cx)))))
            .into_any_element()];
        let made = self.val("made");
        if made.is_object() {
            v.push(if text(&made["role"]).starts_with("agent") { self.agent_link(&made, cx) } else { self.link(&made, cx) });
        }
        v.extend(self.agents(cx));
        let links = self.val("/api/links");
        let rows: Vec<AnyElement> = all(&links).iter().map(|x| {
            let (id, r) = (text(&x["id"]), text(&x["role"]));
            // a link's own name after its kind ("agent:oauth Claude")
            let named = x["label"].as_str().and_then(|l| l.trim_start_matches("link:").split_once(':')).map(|(_, n)| n.trim()).filter(|n| !n.is_empty()).map(|n| format!(" · {n}")).unwrap_or_default();
            let until = x["expires"].as_f64().map_or("until the server stops".into(), left);
            Row::new(if r.starts_with("agent") { "bot" } else if r == "control" { "hand" } else { "eye" }, format!("{}{named}", role(&r)), format!("{} · {until}", self.name_of(&x["phone"], cx)))
                .tail(act(format!("revoke {id}"), "Revoke", "").on_click(cx.listener(move |p, _, window, cx| p.post("/api/links/revoke", json!({"id": id}), "Link revoked", window, cx)))).show(cx)
        }).collect();
        v.push(section("Links made", vec![], if links.is_null() { vec![plain("Reading…", cx)] } else if rows.is_empty() { vec![plain("No links yet", cx)] } else { rows }, cx));
        v
    }

    fn made_line(&self, m: &Value, cx: &App) -> String {
        format!("{} · {} · {}", role(&text(&m["role"])), self.name_of(&m["phone"], cx), left(num(&m["expires"])))
    }

    fn link(&self, m: &Value, cx: &mut Cx) -> AnyElement {
        let urls = all(&m["urls"]);
        h_flex().items_start().flex_wrap().gap_3().p_3().rounded_md().border_1().border_color(cx.theme().border)
            .children(self.qr.clone().map(|q| div().flex_none().p_1p5().rounded_md().bg(white()).child(img(q).size(px(104.)))))
            .child(v_flex().flex_1().min_w(px(200.)).gap_2().child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.made_line(m, cx))).children(urls.iter().map(|u| {
                let (url, kind) = (text(&u["url"]), match u["kind"].as_str().unwrap_or("") { "local" => "This machine", "lan" => "Local network", "tailscale" => "Tailscale", "funnel" => "Funnel", "cloudflared" => "Cloudflare", o => o }.to_string());
                let c = url.clone();
                h_flex().gap_2().text_xs().child(badge("", kind)).child(div().flex_1().min_w_0().truncate().child(url.clone())).child(act(format!("copy {url}"), "Copy", "").on_click(move |_, window, cx| copy(c.clone(), window, cx)))
            })).when(urls.iter().all(|u| u["kind"] == "local"), |d| d.child(h_flex().gap_2().child(muted("This machine only", cx)).child(act("share-remote", "Remote access", "A tunnel makes links reach other machines").on_click(cx.listener(|p, _, window, cx| { window.close_dialog(cx); p.go(Route::Settings, window, cx) }))))))
            .into_any_element()
    }

    /// A new agent link: its address, its token, and how a client takes it
    fn agent_link(&self, m: &Value, cx: &mut Cx) -> AnyElement {
        let (url, tok) = (best(m), text(&m["token"]));
        let setups = clients(&url, &tok);
        let (id, _, place, snippet) = setups.iter().find(|s| s.0 == self.or("client", "claude")).unwrap_or(&setups[0]).clone();
        // on screen the token is shortened; Copy copies it whole
        let short = format!("{}…", tok.chars().take(6).collect::<String>());
        let shown = if tok.is_empty() { snippet.clone() } else { snippet.replace(&tok, &short) };
        let line = |k: &'static str, shown: String, whole: String| h_flex().gap_3().text_xs().child(muted(k, cx).w(px(48.))).child(div().flex_1().min_w_0().truncate().child(shown)).child(act(format!("copy {k}"), "Copy", "").on_click(move |_, window, cx| copy(whole.clone(), window, cx)));
        v_flex().gap_2p5().p_3().rounded_md().border_1().border_color(cx.theme().border)
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.made_line(m, cx)))
            .child(line("MCP", url.clone(), url.clone())).child(line("Token", short, tok))
            .child(h_flex().gap_2().flex_wrap().child(muted("Add to", cx)).child(pick("client", setups.iter().map(|s| (s.0.to_string(), s.1.to_string())).collect(), id, "", false, self.chooses("client", cx))).child(muted(place, cx).flex_1())
                .child(act("copy setup", "Copy", "").on_click(move |_, window, cx| copy(snippet.clone(), window, cx))))
            .child(div().p_2().rounded_md().bg(cx.theme().muted).text_xs().child(shown))
            .into_any_element()
    }

    /// The agents connected over MCP now, and their last calls
    fn agents(&self, cx: &mut Cx) -> Option<AnyElement> {
        let (sessions, audit) = (self.val("/api/mcp/sessions"), self.val("/api/mcp/audit?n=12"));
        let calls: Vec<&Value> = all(&audit["entries"]).iter().filter(|e| e.get("tool").is_some()).rev().take(8).collect();
        if all(&sessions).is_empty() && calls.is_empty() {
            return None;
        }
        let mut rows: Vec<AnyElement> = all(&sessions).iter().map(|x| Row::new("bot", text(&x["who"]), format!("{} · {} running · {} pool devices · idle {} s", text(&x["scope"]), num(&x["calls"]), num(&x["pool_devices"]), num(&x["idle_s"]))).show(cx)).collect();
        if rows.is_empty() {
            rows.push(plain("None connected", cx));
        }
        if !calls.is_empty() {
            let open = self.is("calls");
            rows.push(v_flex().px_4().py_2p5().gap_1().child(h_flex().child(muted("Recent calls", cx).flex_1()).child(act("calls", if open { "Hide" } else { "Show" }, "").on_click(cx.listener(move |p, _, _, cx| p.set("calls", !open, cx)))))
                .when(open, |d| d.children(calls.iter().map(|c| h_flex().gap_2().text_xs().child(if c["ok"] == true { badge("success", "ok") } else { badge("error", "failed") }).child(text(&c["tool"])).child(muted(format!("{} · {} · {}", text(&c["phone"]), text(&c["who"]), ago(num(&c["t"]))), cx).flex_1().min_w_0().truncate())))).into_any_element());
        }
        Some(section("Agents", vec![], rows, cx))
    }

    /// Settings › Remote access: the tunnels that make links reach other machines
    pub(super) fn remote_access(&self, cx: &mut Cx) -> AnyElement {
        let u = self.val("/api/urls");
        let a = &u["available"];
        if a.is_null() {
            return section("Remote access", vec![], vec![plain("Looking…", cx)], cx);
        }
        let busy = self.sending("/api/tunnel");
        let tail = a["tailscale_ready"] == true;
        let rows = [
            ("tailscale", "Tailscale", "Your tailnet only", tail, if a["tailscale"] == true { text(&a["tailscale_detail"]) } else { "Not installed".into() }),
            ("funnel", "Funnel", "Public", tail, "Tailscale Funnel: public, through Tailscale".into()),
            ("cloudflared", "Cloudflare", "Public", a["cloudflared"] == true, if a["cloudflared"] == true { "A trycloudflare.com address".into() } else { "Not installed".to_string() }),
        ].into_iter().map(|(kind, label, scope, ok, detail)| {
            let t = all(&u["tunnels"]).iter().find(|t| t["kind"] == kind).cloned().unwrap_or_default();
            let (state, url) = (text(&t["state"]), text(&t["url"]));
            let (up, starting) = (state == "up", state == "starting");
            let mut r = Row::new("globe", label, if up { url.clone() } else if starting { "Starting…".into() } else { scope.into() }).about(format!("{detail} · links still need their token"));
            if up {
                r = r.tail(act(format!("copy {kind}"), "Copy", "Its address").on_click(move |_, window, cx| copy(url.clone(), window, cx)));
            }
            r = r.tail(Switch::new(kind).small().checked(up || starting).disabled((!ok && !up) || starting || busy).on_click(cx.listener(move |p, on: &bool, window, cx| p.post("/api/tunnel", json!({"kind": kind, "on": on}), "", window, cx))));
            if state == "failed" {
                r = r.below(wrong(format!("Failed: {}", t["error"].as_str().unwrap_or("unknown error")), cx));
            }
            r.show(cx)
        }).collect();
        section("Remote access", vec![], rows, cx)
    }

    /// An MCP client that signs in: what it may do, for how long, allowed or denied; the answer goes back to it
    pub(super) fn consent(&mut self, id: &str, cx: &mut Cx) -> (Vec<AnyElement>, Vec<AnyElement>) {
        let v = self.val(&format!("/oauth/request/{id}"));
        if v.is_null() {
            return (vec![], vec![plain("Reading…", cx)]);
        }
        if !v["failed"].is_null() {
            return (vec![], vec![wrong("This request expired or was answered", cx).into_any_element()]);
        }
        let client = v["client"].as_str().unwrap_or("MCP client").to_string();
        let asked = v["scope"].as_str().unwrap_or("mcp:devices").to_string();
        let (scope, dev, ttl) = (self.or("scope", &asked), self.or("oauth-dev", ""), self.or("oauth-ttl", "604800"));
        let busy = self.sending("/oauth/approve") || self.sending("/oauth/deny");
        let body = json!({"id": id, "scope": scope, "phone": if scope == "mcp:devices" && !dev.is_empty() { json!(dev) } else { Value::Null }, "ttl_s": ttl.parse::<u64>().unwrap_or(604800)});
        let answer = |path: &'static str, body: Value| move |p: &mut Pages, _: &ClickEvent, window: &mut Window, cx: &mut Cx| p.send(path, body.clone(), window, cx, |p, v, window, cx| {
            if let Some(to) = v["redirect"].as_str() {
                crate::host::leave_to(to, cx);
                p.go(Route::Devices, window, cx);
            }
        });
        let mut access = vec![setting("Scope", "Devices only: device and app tools, no builds, debugger, sharing or this computer's files. Everything: every tool, as you.", seg("scope", &[("mcp:devices", "Devices only"), ("mcp", "Everything")], &scope, busy, self.chooses("scope", cx)))];
        if scope == "mcp:devices" {
            access.push(setting("Device", "", pick("oauth-dev", self.device_items(cx), &dev, "", busy, self.chooses("oauth-dev", cx))));
        }
        access.push(setting("Expires", "", pick("oauth-ttl", items(&[("86400", "In 1 day"), ("604800", "In 1 week"), ("2592000", "In 30 days")]), &ttl, "", busy, self.chooses("oauth-ttl", cx))));
        access.push(h_flex().px_4().py_2p5().gap_2().justify_end().child(Button::new("deny").small().outline().label("Deny").disabled(busy).on_click(cx.listener(answer("/oauth/deny", body.clone()))))
            .child(main("allow", "check", format!("Allow {client}")).disabled(busy).on_click(cx.listener(answer("/oauth/approve", body)))).into_any_element());
        (vec![], vec![
            section("Request", vec![], vec![v_flex().px_4().py_3().gap_1p5().child(kv("Client", client, "", cx)).child(kv("Returns to", text(&v["redirect"]), "", cx)).child(kv("Asks for", if asked == "mcp" { "Everything" } else { "Devices only" }, "", cx)).into_any_element()], cx),
            section("Access", vec![], access, cx),
        ])
    }
}
