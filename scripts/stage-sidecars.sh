#!/bin/sh
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
triple="$(rustc -vV | sed -n 's/^host: //p')"
dest="$root/apps/desktop/src-tauri/binaries"

cargo build --release --manifest-path "$root/Cargo.toml" -p fugue-core -p fugue-cli
mkdir -p "$dest"
for bin in fugued fugue; do
    cp "$root/target/release/$bin" "$dest/$bin-$triple"
done
echo "staged fugued and fugue for $triple in $dest"
