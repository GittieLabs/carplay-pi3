#!/usr/bin/env bash
# Make the Pi boot quietly and quickly into CarPlay: no rainbow, no penguins, no kernel or systemd
# text, no login prompt on tty1, and none of the services a head unit doesn't need.
#
# Usage:
#   PI=you@<pi-address> scripts/pi-boot-tune.sh           # apply, then reboot the Pi
#   PI=you@<pi-address> scripts/pi-boot-tune.sh --report  # boot time and the slowest units
#   PI=you@<pi-address> scripts/pi-boot-tune.sh --undo    # put everything back
#
# sudo on the Pi may ask for your password once. It is safe to run again. The first run keeps
# cmdline.txt and config.txt as *.carplay-orig.
# Kernel messages move to tty3 (Ctrl+Alt+F3 with a keyboard plugged in). SSH is unaffected.
# Logs are kept on the SD card across power-offs, so a drive's undervoltage warnings can be read
# afterwards: journalctl --list-boots, then journalctl -k -b -1 | grep -i volt
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ -z "${PI:-}" || "$PI" != *@* ]]; then
  echo "Set PI=user@host, e.g. PI=you@192.168.1.50 $0" >&2
  exit 2
fi

case "${1:-apply}" in
  apply|--apply) mode=apply ;;
  --undo) mode=undo ;;
  --report) mode=report ;;
  *) echo "Unknown option: $1 (use --report or --undo)" >&2; exit 2 ;;
esac

# Services a head unit in a car never needs. CarPlay's Bluetooth and Wi-Fi live in the dongle,
# so the Pi's own Bluetooth goes too. The apt and man-db timers are Persistent, so in a car that
# is off most of the day they fire on nearly every boot and fight headunit for the SD card.
# Wi-Fi stays, for SSH.
services="bluetooth.service hciuart.service ModemManager.service NetworkManager-wait-online.service"
services="$services apt-daily.timer apt-daily-upgrade.timer man-db.timer e2scrub_all.timer"
services="$services e2scrub_reap.service"
services="$services triggerhappy.service triggerhappy.socket"

# The remote part is passed as an argument rather than on stdin, so ssh -t leaves the terminal
# free for sudo to ask for the password (Pi OS Imager users have no passwordless sudo).
remote=$(cat <<'REMOTE'
set -euo pipefail
boot=/boot/firmware
[ -d "$boot" ] || boot=/boot
cmdline="$boot/cmdline.txt"
config="$boot/config.txt"
state=/etc/carplay/boot-tune.disabled
# Sorts after Pi OS's /usr/lib/systemd/journald.conf.d/40-rpi-volatile-storage.conf, so it wins.
journal_conf=/etc/systemd/journald.conf.d/90-carplay-persistent.conf

if [ "$mode" = report ]; then
  systemd-analyze || true
  echo
  systemd-analyze blame --no-pager | head -15
  echo
  systemd-analyze critical-chain --no-pager carplay-headunit.service || true
  exit 0
fi

if [ "$mode" = undo ]; then
  for f in "$cmdline" "$config"; do
    if [ -f "$f.carplay-orig" ]; then sudo cp "$f.carplay-orig" "$f"; echo "restored $f"; fi
  done
  if [ -f "$state" ]; then
    # shellcheck disable=SC2046
    sudo systemctl unmask $(cat "$state") 2>/dev/null || true
    # shellcheck disable=SC2046
    sudo systemctl enable $(cat "$state") 2>/dev/null || true
    sudo rm -f "$state"
  fi
  sudo systemctl unmask getty@tty1.service
  sudo systemctl enable getty@tty1.service
  sudo rm -f /etc/cloud/cloud-init.disabled
  sudo rm -f "$journal_conf"
  sudo systemctl restart systemd-journald
  echo "Undone. Reboot to take effect: sudo reboot"
  exit 0
fi

# --- cmdline.txt: one line of kernel arguments ---
[ -f "$cmdline.carplay-orig" ] || sudo cp "$cmdline" "$cmdline.carplay-orig"
new=$(awk '
  BEGIN {
    # Arguments we set; any existing copy is dropped first so reruns do not stack them.
    n = split("quiet loglevel=3 logo.nologo vt.global_cursor_default=0 systemd.show_status=false rd.udev.log_level=3", want, " ")
    for (i = 1; i <= n; i++) { k = want[i]; sub(/=.*/, "", k); drop[k] = 1 }
    drop["splash"] = 1
  }
  {
    out = ""
    for (i = 1; i <= NF; i++) {
      a = $i; k = a; sub(/=.*/, "", k)
      if (k in drop) continue
      # Kernel text goes to tty3, so nothing ever writes over the CarPlay picture on tty1.
      # The Pi firmware prints "Undervoltage detected!" at crit level, which loglevel alone
      # does not hide.
      if (a == "console=tty1") a = "console=tty3"
      out = out (out == "" ? "" : " ") a
    }
    for (i = 1; i <= n; i++) out = out " " want[i]
    print out
  }' "$cmdline")
if ! printf '%s' "$new" | grep -q 'root='; then
  echo "refusing to write a cmdline.txt with no root=: $new" >&2; exit 1
fi
echo "$new" | sudo tee "$cmdline" >/dev/null
echo "cmdline.txt: $new"

# --- config.txt: our block at the end, replaced on rerun ---
[ -f "$config.carplay-orig" ] || sudo cp "$config" "$config.carplay-orig"
tmp=$(mktemp)
sed '/^# carplay-pi3 begin/,/^# carplay-pi3 end/d' "$config" > "$tmp"
cat >> "$tmp" <<'EOF'
# carplay-pi3 begin (scripts/pi-boot-tune.sh)
[all]
# No rainbow square at power on.
disable_splash=1
# Don't wait before loading the kernel.
boot_delay=0
# The dongle does CarPlay's Bluetooth; the Pi's own radio is unused.
dtoverlay=disable-bt
# carplay-pi3 end
EOF
sudo cp "$tmp" "$config"   # the boot partition is FAT, so no install -m
rm -f "$tmp"
echo "config.txt: added disable_splash, boot_delay=0, disable-bt"

# --- services ---
sudo mkdir -p /etc/carplay
disabled=""
for s in $services; do
  if systemctl list-unit-files --no-legend "$s" 2>/dev/null | grep -q .; then
    if [ "$(systemctl is-enabled "$s" 2>/dev/null || true)" != masked ]; then
      sudo systemctl disable --now "$s" >/dev/null 2>&1 || true
      disabled="$disabled $s"
    fi
  fi
done
if [ -n "$disabled" ]; then
  { [ -f "$state" ] && cat "$state"; echo "$disabled"; } | tr ' ' '\n' | sed '/^$/d' | sort -u \
    | sudo tee "$state" >/dev/null
  echo "disabled:$disabled"
fi

# --- logs: keep them on the SD card ---
# Pi OS keeps the journal only in RAM, so everything from a drive was lost when the ignition cut
# power. journald copes with a power cut mid-write by setting a damaged file aside. Crit messages
# such as "Undervoltage detected!" are written at once, the rest within SyncIntervalSec.
sudo mkdir -p /etc/systemd/journald.conf.d /var/log/journal
printf '%s\n' '# scripts/pi-boot-tune.sh: keep logs across power-offs, capped so they cannot fill the card.' \
  '[Journal]' 'Storage=persistent' 'SystemMaxUse=50M' 'SyncIntervalSec=30s' \
  | sudo tee "$journal_conf" >/dev/null
sudo systemctl restart systemd-journald
sudo journalctl --flush
echo "logs kept on the SD card (50 MB cap)"

# No login prompt drawn on tty1. Plug in a keyboard and press Ctrl+Alt+F2 for a console login.
sudo systemctl mask getty@tty1.service >/dev/null 2>&1
echo "masked getty@tty1"

# cloud-init applies Raspberry Pi Imager's settings on the first boot, then only costs time.
if [ -d /etc/cloud ] && [ ! -f /etc/cloud/cloud-init.disabled ]; then
  sudo touch /etc/cloud/cloud-init.disabled
  echo "disabled cloud-init"
fi

echo
echo "Done. Reboot to take effect: sudo reboot"
echo "Then compare boot times with: scripts/pi-boot-tune.sh --report"
REMOTE
)
# shellcheck disable=SC2029  # mode, services and the script are meant to expand here, on the Mac.
ssh -t "$PI" "mode=$mode services='$services' bash -c $(printf '%q' "$remote")"
