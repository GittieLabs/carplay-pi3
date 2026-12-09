#!/usr/bin/env bash
# Build the Pi binaries inside a Debian container that matches Pi OS.
# Usage: scripts/build-pi.sh            (auto: native arm64 on Apple Silicon, cross on x86_64)
#        scripts/build-pi.sh --native   (force arm64 container)
#        scripts/build-pi.sh --cross    (force x86_64 cross container)
set -euo pipefail
cd "$(dirname "$0")/.."

mode="${1:-auto}"
if [[ "$mode" == "auto" ]]; then
  case "$(uname -m)" in
    arm64|aarch64) mode="--native" ;;
    *)             mode="--cross" ;;
  esac
fi

case "$mode" in
  --native) file=docker/Dockerfile.pi;    image=carplay-pi-build:native; platform=linux/arm64 ;;
  --cross)  file=docker/Dockerfile.cross; image=carplay-pi-build:cross;  platform=linux/amd64 ;;
  *) echo "unknown mode $mode" >&2; exit 2 ;;
esac

docker build --platform "$platform" -f "$file" -t "$image" docker/

# Separate target dir so container builds never fight with builds on your Mac.
docker run --rm --platform "$platform" \
  -v "$PWD":/src \
  -v carplay-cargo-registry:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/src/target/pi \
  "$image" \
  cargo build --release --target aarch64-unknown-linux-gnu \
    -p headunit -p carlink-dump --features headunit/pi

echo
echo "Built:"
ls -lh target/pi/aarch64-unknown-linux-gnu/release/{headunit,carlink-dump}
