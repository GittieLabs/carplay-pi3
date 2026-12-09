# carplay-pi3

Apple CarPlay on a Raspberry Pi 3 Model B v1.2, in Rust, through a Carlinkit CPC200-CCPA dongle. Headless Raspberry Pi OS, video decoded in hardware and drawn straight to a 7 inch HDMI touchscreen.

Status: M1 (talk to the dongle) works on hardware. On Dec 3, 2026, `carlink-dump` on a Mac opened a CPC200-CCPA, sent the boot sequence, got an iPhone connected over wireless CarPlay and saved 1024x600 H.264 of the CarPlay home screen that decodes cleanly. The same run on the Pi 3, with the dongle on the Pi's USB, worked the same way: 155 frames in 60 seconds, no errors. Next is M2, video on the panel. See SPEC.md for the milestones and docs/PROTOCOL.md "Bench findings" for what the dongle did.

## Quick start

On your Mac or Linux box:

```sh
rustup show                      # installs the pinned toolchain
cargo test --workspace           # protocol tests, no hardware needed
scripts/build-pi.sh              # builds the Pi binaries in Docker
PI=you@carplay.local scripts/deploy.sh   # "you" = the user you made in Raspberry Pi Imager
```

On the Pi, before any of this, do the M0 bench check in SPEC.md. It proves the hardware decoder and the dongle work with a known good host before you debug your own code.

## Files

| Path | What it is |
|---|---|
| SPEC.md | Goals, non goals, success criteria, milestones, other dongle models |
| CLAUDE.md | Conventions, build, deploy and bench testing, Pi gotchas |
| BUILD_PROMPT.md | The prompt to paste into Claude Code to build M1 |
| docs/STACK_DECISION.md | Why each part of the stack was picked, with tradeoffs |
| docs/PROTOCOL.md | Everything known about the dongle protocol, with sources |
| docs/HARDWARE.md | Measured facts about the display, touch and power, and bench lessons |
| crates/carlink-proto | Wire format, no I/O, tested |
| crates/carlink-usb | Finding and opening the dongle with nusb |
| crates/carlink-media | GStreamer video and audio, behind the `gst` feature |
| crates/carlink-input | Touch panel through evdev |
| apps/headunit | The binary systemd runs on the Pi |
| tools/carlink-dump | Bench tool for listing and logging the dongle |
| config/headunit.example.toml | Example config; copy to config/headunit.toml, which deploy.sh sends to the Pi |
| deploy/ | udev rule and systemd unit |
| docker/ | Build images matching Pi OS Trixie (native arm64 and x86 cross) |
| scripts/ | build-pi.sh and deploy.sh |
| fixtures/ | Captured dongle traffic for replay tests |

## License

MIT OR Apache-2.0. Protocol facts come from pycarplay (MIT), carlinkit-cxx (Apache-2.0) and FastCarPlay (GPL-3.0, read for facts only, no code copied).
