#!/bin/sh
# x86Sim's app for the browser (tools/launcher/app: Rust, GPUI, compiled to WebAssembly), built into
# tools/launcher/core/src/share/dist, which x86sim serve embeds. dist is not committed (its program is 15 MB): build it
# before the launcher (build/release/build.sh does); a launcher built without it says so in the browser. The desktop app
# is the same crate: cargo build --release in tools/launcher/app.
#   build/web.sh
# cargo builds the WebAssembly (the toolchain in app/rust-toolchain.toml), wasm-bindgen-cli (cargo-installed, the version
# the app's Cargo.lock pins; kept in $X86SIM_WEB_TOOLS, default ~/.cache/x86sim/web-tools) its JavaScript. No Node.
set -eu
X=$(cd "$(dirname "$0")/.." && pwd)
A=$X/tools/launcher/app
T=${X86SIM_WEB_TOOLS:-$HOME/.cache/x86sim/web-tools}
OUT=$X/tools/launcher/core/src/share/dist
WB=$(awk '/^name = "wasm-bindgen"$/{getline; gsub(/version = |"/, ""); print; exit}' "$A/Cargo.lock")
if ! "$T/bin/wasm-bindgen" --version 2>/dev/null | grep -qx "wasm-bindgen $WB"; then
	mkdir -p "$T"
	cargo install --locked --quiet wasm-bindgen-cli --version "$WB" --root "$T"
fi
cd "$A"
# (a target directory of its own: other flags than the desktop app's)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$A/target/web}
# (RUSTUP_TOOLCHAIN, set in some shells and containers, would override the pin)
unset RUSTUP_TOOLCHAIN
# GPUI's layout recurses deeper than the 1 MB of stack WebAssembly gets by default. No path of this machine goes into the
# page: each source root has a fixed name (rustc takes the last mapping that matches).
export RUSTFLAGS="-C link-arg=-zstack-size=8388608 --remap-path-prefix=$HOME=/home --remap-path-prefix=$X=/x86sim --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
cargo build --locked --quiet --lib --profile web --target wasm32-unknown-unknown
rm -rf "$OUT.new"
mkdir -p "$OUT.new"
"$T/bin/wasm-bindgen" --target web --no-typescript --out-dir "$OUT.new" --out-name app "$CARGO_TARGET_DIR/wasm32-unknown-unknown/web/x86sim_app.wasm"
cp index.html app.css boot.js mic.js js/duo3d.js icon.png "$OUT.new/"
# (the hub sends the program as it is here, compressed)
gzip -9n "$OUT.new/app_bg.wasm"
rm -rf "$OUT"
mv "$OUT.new" "$OUT"
echo "web.sh: built $OUT ($(du -k "$OUT/app_bg.wasm.gz" | cut -f1) KB, compressed)"
