# Pi 3 CarPlay head unit: spec

Status: M1 done on a Mac, Dec 3, 2026. Wireless CarPlay is the plan (decided Dec 3, 2026).

## What this is

A headless Raspberry Pi 3 Model B v1.2 behind a 7 inch HDMI touchscreen that shows wireless Apple CarPlay from an iPhone, using a Carlinkit CPC200-CCPA dongle. The phone talks to the dongle over Bluetooth and Wi-Fi; the dongle talks to the Pi over USB. The dongle does the CarPlay protocol and Apple's authentication. Our Rust app does everything a head unit does: decode and show the video, play the audio, send touches back, and later carry the mic for Siri and calls.

It's a hobby build, so the real goals are that it works well enough to drive with every day and that the code is clean enough to be worth open sourcing.

## Hardware this targets

The Pi is a Raspberry Pi 3 Model B v1.2 (BCM2837, 4x Cortex A53, 1 GB RAM, VideoCore IV with hardware H.264 decode rated at 1080p30). It runs Raspberry Pi OS Lite 64-bit, Trixie, with no desktop, booting from a Samsung EVO Plus 64 GB card.

The dongle is the Carlinkit CPC200-CCPA, USB ID 1314:1521. It stays plugged into the Pi; the iPhone connects to it wirelessly and charges from its own car charger, not through the Pi. That keeps the Pi 3's shared USB power budget for the dongle and the screen.

The screen is a 7 inch 1024x600 HDMI panel with USB capacitive touch (the ELECROW model we picked, or the Waveshare 7 inch HDMI LCD (C)). The ELECROW reports up to 5 touches; v1 uses one. Measured details are in docs/HARDWARE.md. It has a side-facing 3.5 mm "Earphone" jack carrying HDMI audio, which is how sound gets to the van (see below).

Audio goes to the van's stereo: HDMI audio to the display, out its Earphone jack, a 3.5 mm cable through a ground loop isolator, into the 2012 Odyssey's AUX jack in the front console. The van's volume knob sets overall loudness. The display's jack works (headphones played a test tone on Dec 3, 2026) and needs no extra parts on the Pi. A USB audio adapter is the fallback if the van hums or whines through this path. The Pi's own jack is too noisy. docs/HARDWARE.md "Audio" has the details.

Later parts: a 3.5 mm cable and ground loop isolator for M4, a USB mic for M5, and car power with ignition shutdown for M6.

## Goals for v1

1. Get in the car with a paired iPhone and get the CarPlay home screen on the panel without touching a keyboard or plugging the phone in.
2. Smooth video at 1024x600, 30 fps, decoded in hardware and drawn straight to the display with no desktop.
3. Touch that feels native: tap, scroll and drag in Maps and Music.
4. Media and navigation audio through the van's speakers via its AUX input, with nav prompts mixing over music.
5. Siri and phone calls through a USB mic.
6. Survives real life: phone leaving and coming back (walking away, Bluetooth or Wi-Fi toggled), dongle replugged or rebooting, ignition off and on, all without a reboot or a corrupted card.
7. A protocol crate with no I/O, tested on a Mac, that someone else could reuse.

## Non goals for v1

Android Auto. Wired CarPlay: the phone plugged into the dongle. `BootConfig::wifi_band = None` and `carlink-dump --no-wifi` leave the Wi-Fi commands out for a bench test, but nothing else supports or tests it. Multi touch and pinch zoom. Our own launcher, menus or UI beyond a "connect your phone" screen. CAN bus, steering wheel buttons, backup camera (planned after v1 as M7). Updating the dongle's firmware from Linux. Special support for the Pi 4 or 5 (they should work, but nobody tests them here).

## Success criteria

v1 is done when these all pass on the Pi 3 in the car.

| Check | Target |
|---|---|
| Cold boot to CarPlay home screen with a paired phone in the car | 30 seconds or less |
| Video | 1024x600 at 30 fps, no visible stutter or tearing over a 30 minute drive |
| CPU while playing Maps plus music | under 50% averaged across 4 cores, no thermal throttling on a warm day (check `vcgencmd get_throttled`) |
| Touch | taps land where you touch, drag in Maps tracks your finger |
| Audio | music and nav play together, no crackle at idle or under load |
| Siri and calls | wake Siri from the screen, place a call, the other side hears you |
| Reconnect | turn the phone's Bluetooth off and on 10 times, CarPlay comes back each time within 30 seconds |
| Power | yank power 20 times mid-playback, the Pi boots fine every time |

The 30 second boot and reconnect and 50% CPU numbers are targets we picked, not measured limits. On the M1 bench the first video frame came about 25 seconds after the phone connected, but headunit in M2 got its first frame 7.6 seconds after opening the dongle (phone connected at 3.3 s), plus about 5 seconds starting GStreamer. Cold boot to video is still unmeasured.

## Milestones

**M0, bench check (no Rust yet).** Flash Pi OS Lite 64-bit Trixie, enable SSH, boot on the bench. Confirm the hardware decoder shows up (`v4l2-ctl --list-devices`, look for bcm2835-codec). Play a 1024x600 H.264 test file with `gst-launch-1.0 filesrc location=test.h264 ! h264parse ! v4l2h264dec ! kmssink`. Plug in the CCPA, see 1314:1521 in `lsusb`. Build and run FastCarPlay once as a known good baseline. Exit criteria: CarPlay plays smoothly through FastCarPlay on this Pi. If it stutters, stop and rethink the hardware before writing code.

**M1, talk to the dongle.** carlink-proto covers framing plus Open, Heartbeat, Touch, VideoData, AudioData and SendFile, each with tests. carlink-usb claims the interface, runs reader and writer threads, sends the boot files and Open, and keeps the 2 second heartbeat. carlink-dump logs every message and writes `--video out.h264`. Exit criteria: the phone connects, and we get a .h264 file that plays in VLC and shows the CarPlay screen. Done Dec 3, 2026 on a Mac, over wireless.

**M2, video on screen.** headunit feeds VideoData into the GStreamer pipeline (appsrc, h264parse, v4l2h264dec, kmssink). Exit criteria: CarPlay on the panel at 1024x600, 30 fps, CPU logged. Done Dec 7, 2026 on the Pi as the systemd service: up to 28.5 fps while dragging Maps, 3% system CPU at most (docs/HARDWARE.md "headunit on the panel").

**M3, touch.** carlink-input reads the panel through evdev, scales to 0 to 10000, sends Down, Move, Up. Exit criteria: you can drive the CarPlay UI by touch alone.

**M4, audio out.** Each stream the dongle opens is resampled and mixed in headunit (docs/STACK_DECISION.md section 6), out through HDMI to the display's Earphone jack. Exit criteria: music plus nav prompts together, volume follows the dongle, no hum or whine through the van's speakers with the engine running. On the bench Dec 7, 2026: music and nav prompts play clean together on headphones; the music dips under each prompt (the dongle's ducking ramps) and pauses while Siri is up (the phone sends media stop). In the van Dec 8, 2026: music through the AUX jack, and the music dips under a nav prompt. Still to do: listen for whine with the engine running.

**M5, mic.** Capture 16 kHz mono from a USB mic when the dongle asks for it (command 1 starts, command 2 stops; it asks for both Siri and calls), send it back as AudioData. Exit criteria: Siri hears you, a call works both ways. Built Dec 7, 2026: headunit opens the first capture device it finds (or the one in `[mic] alsa_device`) and sends its audio only while the phone has the mic open. On the bench, a recorded question played through an ALSA loopback as the mic got a spoken answer from Siri. Still to do: the real USB mic once it arrives, and a call both ways with a second person.

**M6, car ready.** systemd service, udev hotplug, reconnect loop, read-only root via the raspi-config overlay, ignition sense and clean shutdown, install in the car. Exit criteria: the success criteria table passes. Done so far: headunit reopens the dongle after a drop, and asks for a key frame at Open and every 5 s, so restarting headunit while the phone's session carries over brings the picture back (Dec 7, 2026).

### After v1: the van build

These mostly fit the van, which is planned for a Pi 4 with the 10.1 inch screen. The Triumph keeps the Pi 3. M7 still has to work on the Pi 3, because that's what is in the van today.

**M7, reverse camera.** CarPlay can't show a backup camera, so headunit switches the screen to a camera feed while the van is in reverse, and back to CarPlay when it leaves reverse.

Hardware:
- **Camera.** An analog CVBS/NTSC backup camera, not a USB (UVC) one. The run from the rear of the van to the dash is about 5 m, which is past what USB 2.0 reaches without an active extension. Analog runs any length over RCA cable, and these cameras are waterproof, wide angle and already mirrored. Many cheap cameras ship as AHD 720p, which a composite capture dongle can't read: buy CVBS, or one with an AHD/CVBS switch. Prefer one whose guide lines can be turned off.
- **Capture dongle.** A USB composite capture dongle with a UTV007 chip, which the kernel's `usbtv` driver supports at 720x480. Listings rarely name the chip, so confirm on the bench that it shows up as a V4L2 device before installing.
- **Reverse signal.** The reverse light's 12 V goes through a fused optocoupler module into a Pi GPIO. Check a wiring diagram for a reverse wire behind the dash before running one to the taillight.

Software:
- **Trigger.** headunit reads the GPIO with the gpio-cdev interface (for example the gpiocdev crate) and debounces it. High means show the camera.
- **Pipeline.** GStreamer v4l2src into the same kmssink, swapped in for the CarPlay video branch.
- **Resolution.** Capture at 720x480, the dongle's native size, and let headunit scale it. Raw 720x480 at 30 fps is about 20 MB/s. That should fit on the Pi 3's USB 2.0 link, which the CarPlay dongle shares, but it has to be measured with both running.
- **CarPlay while the camera shows.** Keep the dongle session and audio running. Stop decoding CarPlay video and drop its frames, so the Pi 3 decodes one stream at a time. On leaving reverse, send command 12 (key frame request, docs/PROTOCOL.md) right away instead of waiting for the 5 s timer.
- **Failure.** If the camera can't be opened, stay on CarPlay and log the error. Never show a black screen.

Exit criteria:
- Shifting into reverse shows the camera within about half a second.
- Shifting out returns to CarPlay within about half a second.
- Audio never drops.
- Undervoltage stays at 0x0 (`get_throttled` in the stats line) while the camera and CarPlay run together.

**M8, parking sensors.** Three or four waterproof ultrasonic sensors in the rear bumper (JSN-SR04T or DFRobot A02YYUW, about 25 cm to 4 m). The Pi can't time the echoes reliably, so a microcontroller (a Raspberry Pi Pico or an ESP32) reads them and sends distances over USB serial about 10 times a second. headunit draws a distance bar over the camera picture and mixes a warning beep into the audio through `carlink_media::mix`. Exit criteria:
- Distances on screen match a tape measure within 5 cm from 30 cm to 2 m.
- The beep speeds up as the van gets closer, and plays over music.
- Losing the microcontroller hides the bar instead of showing a stale distance.

**M9, side cameras (stretch).** Cameras under the side mirrors to help with parking, possibly shown with the turn signal through the same optocoupler setup. Three more capture dongles won't fit on the Pi 3's shared USB link. Either use an analog quad-split box that combines several cameras into one capture dongle, or wait for the Pi 4. Scope and exit criteria are to be decided after M7 and M8.

## Open questions

Audio: whether the ground loop isolator is enough to kill alternator whine in the van. Command 22 (audio transfer on) answered Dec 8, 2026: with `[audio] transfer = "bluetooth"` the phone sends music, calls and Siri through the van's own Bluetooth and hands-free mic, an alternative to the AUX cable and the USB mic (docs/HARDWARE.md "The van's Bluetooth instead"). Still open on that route: whether nav prompts come through, and whether switching back to `usb` takes effect without the phone reconnecting.

Answered by M1: our dongle speaks the plain 0x55aa55aa framing, and it needs the Wi-Fi commands (1000, 25, then 1002) before it connects a phone. docs/PROTOCOL.md "Bench findings" has the rest. Still open: whether first pairing works over Bluetooth alone (on the bench it happened with the phone on a data cable, then CarPlay ran wireless); whether the phone reconnects on its own when the dongle reboots, which it does after every session, and in the car after ignition off and on; and whether the dongle's 5 GHz Wi-Fi (channel 36 on the bench) is clean enough in the car. Whether v4l2h264dec hands kmssink buffers it can show directly on the Pi 3, or needs a conversion step, gets answered in M0. HDMI audio quality in the car decides whether we need the USB DAC.

Reverse camera:
- Whether kmssink on the Pi 3 takes the capture dongle's YUYV directly or needs videoconvert, and what that costs in CPU.
- Whether swapping the video branch in a running pipeline is fast enough for half a second, or whether two pipelines sharing the display works better.

Power: whether the undervoltage seen once at engine start in the van (Dec 2026) comes from the cranking dip. The saved journal's `-o short-monotonic` timestamps will show whether every warning falls in the first seconds of a boot.

## If you end up with a different dongle

The kit targets the CCPA, but most of it carries over.

The **CPC200-Autokit** and the wired **CPC200-CCPM** show up as 1314:1520 instead of 1521. The udev rule and `carlink_usb::PRODUCT_IDS` already accept both, so nothing changes in code. Hudiy users report the CCPM doesn't work with Hudiy, and the reason isn't public, so expect M1 to be where any difference shows up.

The **CCPA-MIC** has its mic in the dongle. Our plain CCPA doesn't: with command 15 (use the dongle's mic) sent at boot, Siri still heard nothing, and the dongle asked the host for mic audio anyway (Dec 7, 2026, docs/PROTOCOL.md "Bench findings"). So M5 needs the USB mic.

The **U2W, U2W Plus, 4.0, 5.0 / 2air and Mini** adapters won't work at all. They turn a car's existing CarPlay into wireless and expect a real CarPlay head unit on the other end, which the Pi is not.

Newer firmware on any model may switch to the encrypted framing. FastCarPlay's source is the reference if we need to support it.
