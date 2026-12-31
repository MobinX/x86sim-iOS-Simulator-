---
name: hub-ui
description: Build, change or review x86Sim's app (tools/launcher/app, Rust + GPUI Kit), one source for the desktop program and the hub's page in a browser (WebAssembly, strict CSP), so both stay the same, consistent in layout and spacing, and tested. Use for any edit to tools/launcher/app (pages, panels, the device's screen, js/, the 3D iPhone Duo), for a UI review, or when its tests or tests/hub-web/run.mjs fail.
---

# The app

`tools/launcher/app` is x86Sim's only GUI: `x86sim-app` on the desktop (`x86sim open`) and the page `x86sim serve` sends to
a browser. Both talk only to the hub (its JSON API and a device's socket), so anything one can do the other can, and
nothing is written twice.

## Where things are

| | |
|---|---|
| `src/lib.rs` | `Hub`: the device list and state read every 1.5 s, sidebar, header, the open device, windows of their own |
| `src/pages/` | the hub's pages: `Route` (its address), `Pages` (what each reads and how often: `wants`; `post`, `send`), a file a page |
| `src/screen.rs`, `input.rs`, `device.rs` | a device's screen: socket, pointer, keys; its tools |
| `src/panels.rs` | the panels beside a device |
| `src/ui.rs`, `pages/mod.rs` | building blocks: `field`, `row`, `kv`, `badge`, `seg`, `pick`, `tip`; `section`, `Row`, `button` / `main` |
| `src/net.rs`, `host.rs`, `picture.rs` | **the only files that differ** between desktop and browser (`mod imp` twice, the same functions) |
| `js/` | the browser's half of those: video under the app's canvas, sound, files, the 3D phone (`duo3d.js`) |
| `src/duo3d.rs`, `duo3d/` | the 3D iPhone Duo on the desktop: the same model, camera and gestures as `duo3d.js`; change both |
| `../hubapi` | the API's types, shared with the server |

## House rules (the user's)

- **One source.** No `cfg(target_family = "wasm")` outside those three files except for a control only one side has.
- **No explanatory text on screen.** Titles, labels, terse ` · ` facts, badges, buttons. Explanations are tooltips (`tip`,
  `.tooltip`). Errors: one line, with a button that helps.
- **GPUI Kit's own theme**: its colours, sizes and controls, light and dark. No brand colours.
- **Strict CSP** (the hub handles Apple ID credentials): no inline script or style in `index.html`, no `eval`. A password
  field is emptied as it is sent; the password goes to this machine's hub only.
- **No hub keyboard shortcuts.** Keys go to the device's screen while it has the focus.

## Layout

- A page is 820 px wide at most (Devices 1100), `p_6`, sections `gap_5`; a section is a title with its actions, then one
  card of rows (`px_4 py_2p5`). No nested cards. `text_xl` page title, `text_sm` body, `text_xs` muted for secondary facts.
- One `main` (filled) button a view; `button` / `act` (outlined) for the rest, `tool` for icons, danger behind a dialog.
- Below 760 px the sidebar and the panels take the page's place. Check 390 and 1280 px.
- Lists have an empty state and a loading one ("Reading…").

## GPUI in the browser

- The app's canvas is transparent; a device's picture is a DOM canvas under it. Whatever lies over the picture must have a
  ground of its own, and nothing else may paint one there.
- `web_time`, never `std::time::Instant`. No threads: work goes to `cx.spawn`. Files come from the browser (`host::Picked`).
- Only the bundled font is there (Latin, Greek, Cyrillic): no other symbols in text, use an icon (`src/icons.rs`).

## Verify (every change)

```sh
cd tools/launcher/app && cargo test            # the UI in a window that isn't shown, against a fake hub (src/tests.rs)
cargo build --release                          # the desktop app: target/release/x86sim-app
build/web.sh                                   # the page → core/src/share/dist (not committed)
(cd tools/launcher && cargo build --release)   # the hub, with that page in it
node tests/hub-web/run.mjs [--shots DIR]       # the hub's access rules, the app under its CSP in a real browser
```

A control that isn't a kit component is clicked in tests by its id: `.test_support()` on it. Look at what you changed at 1280
and 390 px, light and dark, in both versions, before calling it done.
