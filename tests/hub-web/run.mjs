#!/usr/bin/env node
// x86sim serve as a browser meets it, against a private one with its own X86SIM_ROOT (one stopped fake device that left a
// frame behind): the server's access rules hold (owner-only hub API, the Apple Account and Darling install for this
// machine's browser only, the CSP, gzip), and the app starts under that CSP in a real browser, draws, moves between pages
// and shows the device's picture. What the pages do is tested without a browser: cargo test in tools/launcher/app. It
// never touches a real device.
//
//   node tests/hub-web/run.mjs [--shots DIR]
// X86SIM_BIN: the x86sim program (default: tools/launcher/target/release, then $CARGO_TARGET_DIR/release), built after
// build/web.sh; X86SIM_BROWSER: a Chromium-family browser with WebGL 2 (X86SIM_BROWSER_ARGS: more arguments for it);
// X86SIM_TEST_TMP: where the private dirs go (default: the system's temp dir).
import { mkdtempSync, existsSync, readFileSync, writeFileSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
import { join, dirname } from "node:path";
import { spawn } from "node:child_process";
import { openPage } from "./browser.mjs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const X = join(dirname(fileURLToPath(import.meta.url)), "../..");
const shots = process.argv.includes("--shots") ? process.argv[process.argv.indexOf("--shots") + 1] : null;
const x86sim = [process.env.X86SIM_BIN, join(X, "tools/launcher/target/release/x86sim"), process.env.CARGO_TARGET_DIR && join(process.env.CARGO_TARGET_DIR, "release/x86sim")].find((p) => p && existsSync(p));
if (!x86sim) { console.error("hub-web: x86sim is not built (cd tools/launcher && cargo build --release)"); process.exit(2); }
const browser = [process.env.X86SIM_BROWSER, "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome"].find((p) => p && existsSync(p));
if (!browser) { console.error("hub-web: no Chrome / Chromium (X86SIM_BROWSER)"); process.exit(2); }

const T = mkdtempSync(join(process.env.X86SIM_TEST_TMP || tmpdir(), "x86sim-hubweb-"));
for (const d of ["root/var", "root/runtimes", "rt", "cfg", "state", "scratch", "chrome"]) mkdirSync(join(T, d), { recursive: true });
// the repo's scripts (cli/)
symlinkSync(join(X, "cli"), join(T, "root/cli"));
// a stopped fake device with a log of its own (instance.rs: var/device-a64-*/sim.env; logs: data/var/log/*.log)
const DEV = join(T, "root/var/device-a64-logtest");
mkdirSync(join(DEV, "data/var/log"), { recursive: true });
writeFileSync(join(DEV, "name"), "logtest\n");
// …that left a frame ring behind (a phone that stopped, crashed or rebooted keeps its last frame there). Named in sim.env
// as a boot does (rundir.rs ring_from_env): the default ring dir is the real /run/user/<uid>, the private one too long.
{
  const [fw, fh] = [390, 844], stride = fw * 4, ring = Buffer.alloc(4096 + stride * fh, 0xff);
  ring.fill(0, 0, 4096);
  ring.write("SFBR", 0, "latin1");
  ring.writeUInt32LE(1, 8); ring.writeUInt32LE(stride * fh, 12); ring.writeUInt32LE(fw, 16); ring.writeUInt32LE(fh, 20);
  ring.writeBigUInt64LE(7n, 32); ring.writeUInt32LE(0, 40);
  ring.writeBigUInt64LE(7n, 64); ring.writeBigUInt64LE(BigInt(Date.now()) * 1000000n, 72);
  ring.writeUInt32LE(fw, 80); ring.writeUInt32LE(fh, 84); ring.writeUInt32LE(stride, 88);
  const path = join(T, "rt/x86sim-a64-logtest-simfb.ring");
  writeFileSync(path, ring);
  writeFileSync(join(DEV, "sim.env"), `SIMULATOR_UDID=00000000-0000-0000-0000-00000000AA01\nSIMULATOR_MODEL_IDENTIFIER=iPhone18,1\nSIMFB_RING=/Volumes/SystemRoot${path}\n`);
}
const port = 7450 + Math.floor(Math.random() * 40);
const procs = [];
let failed = 0, passed = 0;
const ok = (c, what) => { if (c) { passed++; console.log("  ok   " + what); } else { failed++; console.log("  FAIL " + what); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function cleanup() { for (const p of procs) try { process.kill(p.pid, "SIGTERM"); } catch {} }
process.on("exit", () => { cleanup(); try { rmSync(T, { recursive: true, force: true }); } catch {} });
const deadline = setTimeout(() => { console.error("hub-web: timed out"); cleanup(); process.exit(3); }, 60000);

const env = { ...process.env, XDG_RUNTIME_DIR: join(T, "rt"), XDG_CONFIG_HOME: join(T, "cfg"), XDG_STATE_HOME: join(T, "state"), X86SIM_ROOT: join(T, "root"), X86SIM_SCRATCH: join(T, "scratch"), X86SIM_NO_AUTO_AOT: "1", X86SIM_LIMITS_DIR: join(T, "limits") };
const srv = spawn(x86sim, ["serve", "run", "--listen", `127.0.0.1:${port}`], { env, stdio: ["ignore", "pipe", "pipe"] });
procs.push(srv);
const base = `http://127.0.0.1:${port}`;
for (let i = 0; i < 100; i++) { try { if ((await fetch(base + "/api/me", { headers: { "X-X86sim": "1" } })).ok) break; } catch {} await sleep(100); }

console.log("server rules");
const h = { "X-X86sim": "1" };
const page = await fetch(base + "/");
const csp = page.headers.get("content-security-policy") || "";
ok(csp.includes("script-src 'self' 'wasm-unsafe-eval'") && !csp.includes("unsafe-inline") && !/'unsafe-eval'/.test(csp), "CSP: own scripts and WebAssembly only, no inline code, no eval");
ok(csp.includes("frame-ancestors 'none'"), "CSP: no framing");
const wasm = await fetch(base + "/app_bg.wasm", { headers: { "Accept-Encoding": "gzip" } });
ok(wasm.ok && (wasm.headers.get("content-type") || "").startsWith("application/wasm"), "the page's WebAssembly is served as application/wasm");
ok(wasm.headers.get("content-encoding") === "gzip", "…gzip-compressed when the browser takes it");
const whole = await fetch(base + "/app_bg.wasm", { headers: { "Accept-Encoding": "identity" } });
ok(!whole.headers.get("content-encoding") && Buffer.from(await whole.arrayBuffer()).subarray(0, 4).toString("latin1") === "\0asm", "…and whole when it does not");
ok((await fetch(base + "/api/hub/state", { headers: h })).ok, "the local browser is the owner: hub state");
// a request through a proxy (as a tunnel's arrive) is not the local browser: no token, no entry
ok((await fetch(base + "/api/hub/state", { headers: { ...h, "X-Forwarded-For": "1.2.3.4" } })).status === 401, "a forwarded request without a token is refused");
// the view token (a watch-only link) can't reach the hub
const st = JSON.parse(readFileSync(join(T, "rt/x86sim-serve.json"), "utf8"));
ok((await fetch(base + "/api/hub/state", { headers: { ...h, Authorization: "Bearer " + st.view_token } })).status === 403, "a view link can't reach the hub API");
// the control token through a tunnel is the owner, but the Apple Account stays this machine's browser's
const tun = { ...h, Authorization: "Bearer " + st.control_token, "X-Forwarded-For": "1.2.3.4", "Content-Type": "application/json" };
ok((await fetch(base + "/api/hub/state", { headers: tun })).ok, "the main control token works through a tunnel");
ok((await fetch(base + "/api/hub/account", { headers: tun })).status === 403, "Apple Account: refused through a tunnel");
ok((await fetch(base + "/api/hub/account/login", { method: "POST", headers: tun, body: JSON.stringify({ apple_id: "a@b.c", password: "x" }) })).status === 403, "Apple Account sign-in: refused through a tunnel");
ok((await fetch(base + "/api/hub/setup/darling", { method: "POST", headers: tun, body: "{}" })).status === 403, "Darling install: refused through a tunnel");
ok((await fetch(base + "/api/hub/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" })).status === 403, "a POST without the X-X86sim header is refused");
const acct = await fetch(base + "/api/hub/account", { headers: h });
ok(acct.ok, "Apple Account: answered for this machine's browser");
const set = await fetch(base + "/api/hub/settings", { method: "POST", headers: { ...h, "Content-Type": "application/json" }, body: JSON.stringify({ card_w: 300, nonsense: 1 }) });
ok(set.ok && (await set.json()).hub.card_w === 300, "hub settings: saved, unknown keys ignored");
ok((await fetch(base + "/api/phones/nope/install?name=a.ipa", { method: "POST", headers: { ...h, Authorization: "Bearer " + st.view_token }, body: "x".repeat(300 * 1024) })).status === 403, "a big upload from a view link is refused before it is read");

console.log("browser");
const args = ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${join(T, "chrome")}`, "--no-first-run", "--no-default-browser-check", "--window-size=1280,860", ...(process.env.X86SIM_BROWSER_ARGS || "--enable-unsafe-swiftshader").split(" "), "about:blank"];
procs.push(spawn(browser, args, { stdio: "ignore" }));
const ws = await openPage(join(T, "chrome"));
if (!ws) { console.error("hub-web: the browser did not start"); process.exit(3); }
let id = 0;
const waiting = new Map(), errors = [];
ws.onmessage = (m) => {
  const j = JSON.parse(m.data);
  if (j.id && waiting.has(j.id)) { waiting.get(j.id)(j); waiting.delete(j.id); }
  if (j.method === "Runtime.exceptionThrown") errors.push(j.params.exceptionDetails.exception?.description || j.params.exceptionDetails.text);
  if (j.method === "Runtime.consoleAPICalled" && j.params.type === "error") errors.push(j.params.args.map((a) => a.value ?? a.description).join(" "));
  if (j.method === "Log.entryAdded" && j.params.entry.level === "error" && !/favicon/.test(j.params.entry.text)) errors.push(j.params.entry.text + " " + (j.params.entry.url || "").replace(base, ""));
};
const cdp = (method, params = {}) => new Promise((r) => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const ev = async (expr) => (await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true })).result?.result?.value;
const waitFor = async (expr, ms = 10000) => { const t = Date.now(); while (Date.now() - t < ms) { if (await ev(expr)) return true; await sleep(100); } return false; };
// (a picture of the page, and how much is on it: a blank page compresses to next to nothing)
const shot = async (name) => { const b = Buffer.from((await cdp("Page.captureScreenshot", { format: "png" })).result.data, "base64"); if (shots) { mkdirSync(shots, { recursive: true }); writeFileSync(join(shots, name + ".png"), b); } return b.length; };
const click = async (x, y) => { for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) { await cdp("Input.dispatchMouseEvent", { type, x, y, button: type === "mouseMoved" ? "none" : "left", clickCount: 1 }); await sleep(40); } };
const size = (width, height) => cdp("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
for (const d of ["Runtime", "Log", "Page"]) await cdp(d + ".enable");
await size(1280, 860);
await cdp("Page.navigate", { url: base + "/?nodesync#/" });
ok(await waitFor("!!document.querySelector('canvas')"), "the app starts under the page's CSP");
await sleep(2500);
ok((await shot("devices")) > 15000, "…and draws");
// the sidebar's foot: Share, Setup, Settings above what runs
await click(70, 808);
ok(await waitFor("location.hash === '#/settings'"), "a click in the sidebar opens a page, which has its address");
await sleep(1200); await shot("settings");
await ev("history.back()");
ok(await waitFor("location.hash === '' || location.hash === '#/'"), "Back goes back");
await ev("location.hash = '#/phone/device-a64-logtest'");
ok(await waitFor("window.__x86simVideo?.n > 0"), "a device's address opens it: the frame it left is shown");
await sleep(800); await shot("device");
await size(390, 760); await sleep(1200);
ok((await shot("device-390")) > 5000, "a phone's window draws it too");
ok(errors.length === 0, "no errors in the console" + (errors.length ? ": " + errors.slice(0, 3).join(" | ") : ""));
clearTimeout(deadline);
console.log(`${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
