#!/usr/bin/env bash
# Install the packages headunit needs, copy the binaries, udev rule, systemd unit and config to
# the Pi, then restart the service.
# Usage: PI=you@carplay.local scripts/deploy.sh [--no-restart]
# The user part of PI is the account the service runs as (the one you made in Raspberry Pi Imager).
# sudo on the Pi may ask for that account's password; ssh -t gives it a terminal to ask on.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ -z "${PI:-}" || "$PI" != *@* ]]; then
  echo "Set PI=user@host, e.g. PI=you@carplay.local $0" >&2
  echo "Pi OS has no default 'pi' user; use the one you made in Raspberry Pi Imager." >&2
  exit 2
fi
PI_USER="${PI%%@*}"
BIN=target/pi/aarch64-unknown-linux-gnu/release

# Fill in the service user so the checked-in unit never needs hand editing.
unit="$(mktemp)"
trap 'rm -f "$unit"' EXIT
sed "s/@HEADUNIT_USER@/$PI_USER/" deploy/carplay-headunit.service > "$unit"

scp "$BIN/headunit" "$BIN/carlink-dump" "$PI":/tmp/
scp deploy/99-carlinkit.rules "$PI":/tmp/
scp "$unit" "$PI":/tmp/carplay-headunit.service
if [[ -f config/headunit.toml ]]; then scp config/headunit.toml "$PI":/tmp/headunit.toml; fi

# GStreamer pieces headunit loads at run time. Pi OS Lite doesn't ship all of them:
#   base: appsrc, audioconvert, audioresample   good: v4l2h264dec   bad: h264parse, kmssink
#   alsa: alsasink (audio out)                  tools: gst-launch-1.0 for testing by hand
# apt only runs when something is missing, so a normal deploy doesn't need the network.
ssh -t "$PI" 'set -e
  missing=""
  for p in gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
           gstreamer1.0-alsa gstreamer1.0-tools; do
    dpkg-query -W -f="\${db:Status-Abbrev}" "$p" 2>/dev/null | grep -q "^ii" || missing="$missing $p"
  done
  if [ -n "$missing" ]; then
    echo "Installing:$missing"
    sudo apt-get update -q && sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q $missing
  fi'

ssh -t "$PI" 'set -e
  sudo install -m 0755 /tmp/headunit /tmp/carlink-dump /usr/local/bin/
  sudo install -m 0644 /tmp/99-carlinkit.rules /etc/udev/rules.d/
  sudo install -m 0644 /tmp/carplay-headunit.service /etc/systemd/system/
  sudo mkdir -p /etc/carplay
  if [ -f /tmp/headunit.toml ]; then sudo install -m 0644 /tmp/headunit.toml /etc/carplay/headunit.toml; fi
  sudo usermod -aG plugdev "$(id -un)"   # so carlink-dump can open the dongle without sudo
  sudo udevadm control --reload-rules && sudo udevadm trigger
  sudo systemctl daemon-reload
  # The unit sets GST_REGISTRY_UPDATE=no, so rebuild the plugin cache here, as the service user,
  # in case this deploy brought new GStreamer packages.
  rm -f ~/.cache/gstreamer-1.0/registry.*.bin
  gst-inspect-1.0 >/dev/null 2>&1 || true'

if [[ "${1:-}" != "--no-restart" ]]; then
  ssh -t "$PI" 'sudo systemctl enable --now carplay-headunit && sudo systemctl restart carplay-headunit && systemctl --no-pager status carplay-headunit | head -15'
fi
