# Stack decision

This walks through each layer, the real options, what each costs on a Pi 3 with 1 GB of RAM, and what we picked. The rule behind every pick: the Pi 3 has four slow cores and one good video decoder, so anything that moves pixels through the CPU is the wrong answer.

Crate versions were checked on crates.io on Dec 2, 2026.

## 1. Language and runtime shape

**Options.** Rust with async (tokio), Rust with plain threads, or reuse a C++ project (FastCarPlay, carlinkit-cxx) and skip the port.

**Tradeoffs.** Reusing C++ gets CarPlay on screen fastest, and we will use FastCarPlay in M0 for exactly that. But the point of this project is a Rust head unit, and no Rust host driver for these dongles exists, so the port is the interesting part. Inside Rust, tokio is great for many sockets and wasted on one USB device. The work here is a reader, a writer, a heartbeat timer and a few media sinks, and GStreamer brings its own threads anyway.

**Pick.** Rust, edition 2024, with plain `std::thread`s and channels. No async runtime in v1. If nusb's async API turns out cleaner for USB reads, use its blocking `.wait()` wrapper or a tiny executor before pulling in tokio.

## 2. USB access

**Options.** `nusb` 0.2.9 (pure Rust, talks to the kernel directly, sync and async), `rusb` 0.9.4 (wrapper over libusb, very mature), or raw usbdevfs ioctls.

**Tradeoffs.** rusb is battle tested and every C project uses libusb, so behavior matches theirs. But it adds a C library to cross compile and link. nusb has no C dependency, so it cross compiles with nothing but a linker, and it also runs on macOS, which means you can poke the dongle from your Mac during M1. The cost is that nusb's API changed a lot between 0.1 and 0.2, so examples on the internet are often stale. Raw ioctls aren't worth it.

**Pick.** nusb 0.2. If we hit a transfer bug we can't explain, rusb is a one crate swap behind the `carlink-usb` boundary.

## 3. H.264 decode

**Options.** Hardware through the VideoCore IV decoder, which current Pi OS exposes as a V4L2 memory to memory device (the bcm2835-codec driver, usually /dev/video10), or software decode with libavcodec on the CPU.

**Tradeoffs.** The decoder is rated for 1080p30 high profile, so 1024x600 at 30 fps is easy for it and leaves the CPU free. Software decode at that size might just keep up on four A53s, but it would eat most of the CPU, heat the board and leave no headroom for audio and USB. The one real risk with hardware: we haven't confirmed on this exact Pi 3 and OS that the decoder shows up and hands frames to the display cleanly. M0 answers that before any Rust gets written.

**Pick.** Hardware decode through V4L2. Software decode stays as a debugging fallback only.

## 4. How we drive the decoder and the display

**Options.**
A. GStreamer through `gstreamer` 0.25 and `gstreamer-app`: `appsrc ! h264parse ! v4l2h264dec ! kmssink`.
B. ffmpeg through bindings, with `h264_v4l2m2m` decode, then our own DRM code with the `drm` crate (0.15) to put frames on screen.
C. Fully native: `v4l2r` (0.0.8) for the decoder plus `drm` for KMS, zero copy with DMA buffers. This is what carlinkit-cxx does in C++.

**Tradeoffs.** A is the least code by far, the elements are the ones Raspberry Pi maintains, and you can test the exact pipeline from the shell with `gst-launch-1.0` before writing Rust. The cost is a large C dependency that you have to cross compile against, and debugging happens in GStreamer's world. B gets the same hardware path with more glue code and ffmpeg's V4L2 support has had rough patches on Pi kernels. C is the cleanest and most educational, but `v4l2r` is pre 1.0 and you'd be writing buffer management and plane setup yourself.

**Pick.** A for v1. Hide it behind `carlink-media` so C can replace it later as a stretch goal without touching the protocol or USB code.

## 5. Display output

**Options.** KMS/DRM plane (direct to the display controller), the legacy framebuffer (/dev/fb0), SDL2 (FastCarPlay's choice), or a Wayland compositor.

**Tradeoffs.** KMS lets the decoded frame go to the screen with no CPU copy, and it's how current Pi OS drives the display (the vc4 driver). The framebuffer is legacy, needs a CPU copy and color conversion per frame, and is the slowest option here. SDL2 is easy and portable but usually means uploading each frame as a texture, which works on a Zero 2W per FastCarPlay but burns more CPU than KMS. Wayland adds a whole compositor to a device that only ever shows one thing.

**Pick.** KMS, through kmssink in v1. The app must own the display, so no desktop and nothing else drawing on tty1.

## 6. Audio out

**Options.** The `alsa` crate (0.12) writing PCM directly, a GStreamer audio pipeline per stream, or PipeWire.

**Tradeoffs.** The dongle opens several streams at different rates (music at 44.1 or 48 kHz, nav and Siri at 16 kHz and others), and they need to mix. Raw ALSA means doing resampling and mixing ourselves or relying on dmix. GStreamer is already linked in for video and does conversion and resampling in a few elements. PipeWire is the nicest mixer, but Pi OS Lite may not run it by default, and FastCarPlay notes that the second channel needs a real sound server.

**Pick.** Mix in our own code (`carlink_media::mix`), then one GStreamer pipeline (`appsrc ! audioconvert ! audioresample ! alsasink`) plays the mix. Changed in M4, Dec 7, 2026: the Pi's HDMI audio device takes one opener at a time and Pi OS sets up no dmix that works with it (HDMI needs IEC958 subframes), and mixing live streams in GStreamer's audiomixer needs exact timestamps the dongle's bursty delivery doesn't give. The mixer converts each stream to 44.1 kHz stereo, holds 80 ms to absorb jitter, follows the dongle's ducking ramps and sums the streams; the output thread is paced by the sound card. Music plus nav played clean at about 7% system CPU. Output goes over HDMI to the screen's Earphone jack and on to the van's AUX input, with a USB audio adapter as the fallback. (Decided Dec 7, 2026, after headphones on that jack played a clean test tone; see docs/HARDWARE.md "Audio".)

## 7. Touch input

**Options.** The `evdev` crate (0.13), libinput bindings, or reading /dev/input by hand.

**Tradeoffs.** We need absolute X and Y and finger up or down from one panel, nothing more. evdev is small, pure Rust, and gives us exactly that. libinput is built for desktops with gestures and acceleration we'd have to turn off.

**Pick.** evdev. Grab the device exclusively so nothing else reads it, scale to the dongle's 0 to 10000 range, single touch only.

## 8. Microphone

**Options.** `alsa` capture, `cpal`, or a GStreamer `alsasrc ! appsink` pipeline.

**Pick.** GStreamer `alsasrc` at 16 kHz mono into an appsink, to stay on one media stack. Decided properly in M5. What the dongle asks for is now known: command 1 when Siri or a call opens the mic, command 2 when it closes (docs/PROTOCOL.md). The dongle has no mic of its own, so a USB mic is required.

## 9. Build and cross compile

**Options.** Build on the Pi itself, `cross` with Docker, a Debian container that matches Pi OS, or cargo-zigbuild.

**Tradeoffs.** Building on the Pi 3 works for pure Rust but GStreamer bindings with 1 GB of RAM and a slow SD card makes every release build a coffee break. The `cross` tool's default images don't carry arm64 GStreamer libs, so you'd maintain a custom image anyway. cargo-zigbuild is great for pure Rust but still needs a sysroot with GStreamer for linking. A container built from the same Debian release as Pi OS gives exact glibc and GStreamer matches. On an Apple Silicon Mac that container is natively arm64, so there's no cross compiling at all. On an Intel Mac or x86 Linux the same Debian release with multiarch arm64 packages and `gcc-aarch64-linux-gnu` does a true cross build.

**Pick.** `scripts/build-pi.sh`, which picks `docker/Dockerfile.pi` (native arm64) on Apple Silicon and `docker/Dockerfile.cross` (x86 cross) otherwise. Both use `debian:trixie` to match Pi OS Trixie. If you flash Bookworm instead, change both FROM lines. Pure Rust crates also cross compile with only `rustup target add aarch64-unknown-linux-gnu` plus a linker, which the kickoff verified for the starter workspace.

## 10. Target OS

**Pick.** Raspberry Pi OS Lite 64-bit, Trixie, flashed fresh. 64-bit costs a little RAM over 32-bit, which 1 GB can afford, and it makes the Rust target the common aarch64 one. A Raspberry Pi staffer says Trixie "feels perfectly usable on Pi 3". Pi OS no longer creates a default `pi` user, so whatever user you set in Raspberry Pi Imager is the one the systemd unit should run as.

## 11. License

FastCarPlay is GPL-3.0, carlinkit-cxx is Apache-2.0, pycarplay is MIT. Reading them for protocol facts is fine. Copying FastCarPlay code would make this repo GPL. The starter uses MIT OR Apache-2.0, the Rust convention, so cite protocol facts but write our own code. Change it if you'd rather be GPL.

## Summary

| Layer | Pick | Fallback |
|---|---|---|
| Runtime | Rust 2024, threads and channels | tokio if USB code begs for it |
| USB | nusb 0.2 | rusb 0.9 |
| Decode | VideoCore IV via V4L2 | libavcodec software, debug only |
| Decode and display glue | GStreamer (appsrc, h264parse, v4l2h264dec, kmssink) | v4l2r plus drm, zero copy |
| Display | KMS plane, no desktop | SDL2 |
| Audio | Our mixer, then one GStreamer pipeline into alsasink | PipeWire |
| Touch | evdev, exclusive grab | none needed |
| Mic | GStreamer alsasrc | alsa crate |
| Build | Debian Trixie container (native arm64 or x86 cross) | build on the Pi |
| OS | Pi OS Lite 64-bit Trixie | Bookworm |
