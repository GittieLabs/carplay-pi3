# CLAUDE.md

Guidance for Claude Code in this repo. Read SPEC.md for what we're building and why, docs/STACK_DECISION.md for why the stack is what it is, docs/PROTOCOL.md for everything known about the dongle, and docs/HARDWARE.md for what we've measured about the display, touch and power.

## What this repo is

A Rust head unit for a Raspberry Pi 3 Model B v1.2 that shows Apple CarPlay through a Carlinkit CPC200-CCPA USB dongle (1314:1521). The dongle does CarPlay itself. We open it, send it config, decode its H.264 to the screen, play its audio, and send touches back.

## Layout

`crates/carlink-proto` is the wire format: headers, message types, encode and parse. It does no I/O and has no dependencies beyond thiserror, so it builds and tests anywhere.
`crates/carlink-usb` finds and opens the dongle with nusb, and owns the reader, writer and heartbeat threads.
`crates/carlink-media` is video and audio output. GStreamer lives behind the `gst` feature so the rest of the workspace builds on a Mac without it.
`crates/carlink-input` reads the touch panel with evdev (Linux only) and turns raw coordinates into `Touch` messages.
`apps/headunit` is the binary that runs on the Pi under systemd.
`tools/carlink-dump` is the bench tool: list dongles, log every message, write video to a .h264 file.
`fixtures/` holds captured traffic for replay tests. Captures can be big, so only small trimmed ones get committed.

## Rules

Rust 2024 edition, stable toolchain. Run `cargo fmt` and `cargo clippy --workspace --all-targets -- -D warnings` before calling anything done.

Keep carlink-proto pure. No threads, no USB, no logging side effects. If something needs I/O it belongs in carlink-usb or the app.

Don't invent protocol fields. Every message type and field in carlink-proto needs a source in docs/PROTOCOL.md (pycarplay, FastCarPlay, carlinkit-cxx, or a capture from our own dongle). If something is unknown, keep it as raw bytes, name it `unknown_N`, and add a row to PROTOCOL.md. Guessing wrong here costs hours on the bench.

Every message type gets a unit test: encode it and check the bytes, or parse a known buffer and check the fields. Use bytes from a real capture when we have one.

Use `tracing` for logs, `thiserror` for error types in library crates, `anyhow` in binaries. No `unwrap()` on anything that touches the dongle or the network; a car can't show you a panic.

Threads and channels, not async. See STACK_DECISION section 1 before adding tokio.

License is MIT OR Apache-2.0. FastCarPlay is GPL-3.0, so read it for protocol facts but don't copy its code. pycarplay (MIT) and carlinkit-cxx (Apache-2.0) are fine to borrow from with attribution.

## Build and test

On the dev machine (Mac or Linux), with no Pi and no dongle:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

That skips GStreamer. To check the Pi feature set compiles on a machine that has GStreamer dev packages:

```sh
cargo clippy --workspace --all-targets --features headunit/pi -- -D warnings
```

For the Pi, build in Docker so glibc and GStreamer match Pi OS exactly:

```sh
scripts/build-pi.sh          # picks native arm64 on Apple Silicon, cross on x86
scripts/build-pi.sh --cross  # force the x86 cross route
```

Binaries land in `target/pi/aarch64-unknown-linux-gnu/release/`. Both Dockerfiles use `debian:trixie` to match Pi OS Trixie. If the Pi runs Bookworm, change the FROM lines in both, or the binary will want a newer glibc than the Pi has.

Deploy over SSH:

```sh
PI=you@<pi-address> scripts/deploy.sh   # carplay.local doesn't resolve on our network, so use the Pi's IP
scripts/deploy.sh --no-restart   # copy files without restarting the service
```

That installs any missing GStreamer packages (plugins base, good, bad, alsa and tools; apt only runs if one is missing), the binaries in /usr/local/bin, the udev rule and the systemd unit. Copy config/headunit.example.toml to config/headunit.toml and edit it for your panel first; deploy.sh sends that file to /etc/carplay/headunit.toml whenever it exists, and git ignores it. Pi OS doesn't create a `pi` user anymore, so `PI=` is required and its user part must be the account you made in Raspberry Pi Imager. It connects with `ssh -t`, because sudo on a Pi OS Imager account asks for the password. The unit sets `GST_REGISTRY_UPDATE=no` so GStreamer doesn't rebuild its plugin cache on every boot (about 11 s on the Pi 3); deploy.sh deletes and rebuilds that cache each time, so rerun it after upgrading GStreamer packages by hand. deploy.sh writes that user into the unit's `User=` line (the checked-in unit has an `@HEADUNIT_USER@` placeholder) and also adds it to the plugdev group so carlink-dump can open the dongle by hand.

For a car, also run `PI=you@<pi-address> scripts/pi-boot-tune.sh` once, then reboot the Pi. It hides the rainbow, the kernel and systemd text and the tty1 login prompt, sends kernel messages to tty3 so a warning like `Undervoltage detected!` can't flash over CarPlay, and turns off services a head unit doesn't need (the Pi's own Bluetooth, ModemManager, the apt and man-db timers, cloud-init). `--report` shows boot time and the slowest units; `--undo` puts it all back.

Logs on the Pi: `journalctl -u carplay-headunit -f`. More detail with `RUST_LOG=debug` in the unit's Environment line. Every 10 s headunit logs a `stats` line: system CPU, its own CPU (GStreamer included), video fps and KiB/s, and `get_throttled`.

The service owns the dongle and the screen. Stop it (`sudo systemctl stop carplay-headunit`) before running carlink-dump or gst-launch by hand, and start it again after.

## Testing without the car

Almost all of this project can be built at a desk. Power the Pi and screen from a wall supply and plug the dongle into the Pi. The phone connects wirelessly once paired. On our bench the first pairing happened with the iPhone plugged into the dongle by a data cable (a charge-only cable never paired); after that, a `carlink-dump` session, which sends the Wi-Fi commands by default, brought the phone up over wireless in about 4 seconds. Pairing over Bluetooth alone (iPhone Settings, General, CarPlay, then the dongle, which advertises as AutoKit-1205) hasn't been tried yet.

`carlink-dump` is the main tool. It lists dongles, logs every message and can write the raw video with `--video out.h264`, which plays in VLC or through the M0 gst-launch pipeline.

Save interesting sessions to `fixtures/` and write replay tests that feed them through carlink-proto. That's how protocol changes get tested on a Mac.

nusb works on macOS too, so early M1 work can talk to the dongle straight from the Mac. Nothing GStreamer related will, though.

To see what a known good host sends, run FastCarPlay on the Pi and capture with usbmon: `sudo modprobe usbmon`, then `sudo tcpdump -i usbmonN -w fastcarplay.pcap` (N is the bus from `lsusb`), and open it in Wireshark.

## Pi gotchas

Check the hardware decoder exists before blaming our code: `v4l2-ctl --list-devices` should list bcm2835-codec, usually /dev/video10.

kmssink needs DRM master, so nothing else can own the display. Boot to the console with no desktop, and don't run anything else that draws on tty1.

If HDMI shows `disconnected` and there's no EDID (`/sys/class/drm/card0-HDMI-A-1/edid` is empty), try another HDMI cable before anything else; a bad cable cost us an evening. If the panel's EDID really is wrong and you get the wrong mode, force it in /boot/firmware/cmdline.txt with something like `video=HDMI-A-1:1024x600@60`. Our ELECROW reports 1024x600 correctly and needs no override.

The Pi 3's USB and Ethernet share one USB 2.0 link. Use Wi-Fi or nothing for SSH while testing video, or at least expect Ethernet traffic to compete.

Audio is mixed inside headunit (`carlink_media::mix`) and played through one GStreamer pipeline, because the HDMI audio device only takes one opener. If headunit logs "audio output failed to start", check that nothing else holds the device (`fuser -v /dev/snd/*`) and that `gstreamer1.0-alsa` is installed (`gst-inspect-1.0 alsasink`).

Check for undervoltage and throttling with `vcgencmd get_throttled`. Anything other than 0x0 means the power supply or cooling is the problem, not the code.
