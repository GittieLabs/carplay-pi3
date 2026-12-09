# carplay-pi3

Apple CarPlay on a Raspberry Pi 3 Model B v1.2, in Rust, through a Carlinkit CPC200-CCPA dongle. Headless Raspberry Pi OS, video decoded in hardware and drawn straight to a 7 inch HDMI touchscreen.

Status, December 2026: working on the bench and in a 2012 minivan. Wireless CarPlay shows on the panel (M2), touch drives it (M3), sound plays through the car either over an AUX cable or the car's own Bluetooth (M4), and Siri and calls hear you through the car's hands-free mic over Bluetooth (M5). A USB mic on the Pi is supported too, but so far only tested with a recorded voice in its place. Still to do is M6, a permanent install: car power with ignition shutdown and a read-only root so a power cut can't corrupt the SD card. SPEC.md has the milestones and docs/PROTOCOL.md "Bench findings" has what the dongle did.

## Vehicles

Tested in a 2012 Honda Odyssey (minivan), with both the AUX and the Bluetooth audio routes.

Nothing here is specific to that van. The head unit doesn't talk to the car at all: no CAN bus, no steering wheel buttons, no replacing the factory radio. It's a standalone screen, and the car only has to supply power and somewhere to send sound. So it should work in any car, truck, van or RV that has:

- **Power.** A 12 V to 5 V supply for the Pi, and its own 5 V supply for the display (docs/HARDWARE.md "Power"). A weak supply shows up as undervoltage in the `stats` log line.
- **A way to get sound into the stereo**, one of the rows below.
- **Somewhere to mount a 7 inch screen** within reach of the driver.

| What the car's stereo has | Config (`[audio]`) | Calls and Siri use | Tested |
|---|---|---|---|
| Bluetooth audio and hands-free calling | `transfer = "bluetooth"` | The car's own mic | Yes, 2012 Odyssey. Pair the phone with the car and put the stereo on its Bluetooth source. Nav prompts weren't heard in the one try |
| A 3.5 mm AUX jack | `transfer = "usb"`, `output = "hdmi"` (the defaults) | A USB mic on the Pi | Yes, 2012 Odyssey. Cable from the display's Earphone jack; add a ground loop isolator if it whines with the engine |
| AUX through a USB audio adapter instead of the display's jack | `transfer = "usb"`, `output = "usb"` | A USB mic on the Pi | Not in a car yet |
| Neither | An FM transmitter on the display's Earphone jack | A USB mic on the Pi | No. Expect worse sound |

A USB port on the stereo, even one labeled USB/AUX, is usually not an audio input: it plays music files from a flash drive or an iPod. Look for a 3.5 mm jack in the console, the glovebox or on the radio's face before giving up on AUX.

Tried it in another vehicle? Open an issue or pull request with the make, model, year and which route worked, and it goes in the tested list.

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
