#!/bin/sh
# The release build with a rebuilt standard library (`cargo small`, .cargo/config.toml).
# Usage: ./build-small.sh [target]   (default: this machine's target). Needs rust-src.
set -eu
cd "$(dirname "$0")"
[ -d "$(rustc --print sysroot)/lib/rustlib/src/rust/library" ] || {
    echo "build-small.sh: run: rustup component add rust-src" >&2
    exit 1
}
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
RUSTC_BOOTSTRAP=1 cargo small --target "$target"
bin="${CARGO_TARGET_DIR:-target}/$target/release/Parousia-Desktop"
echo "built $bin ($(wc -c < "$bin") bytes)"
