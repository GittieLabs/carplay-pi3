# Hardware notes

What we measured on the bench, as opposed to what a listing or datasheet says. docs/PROTOCOL.md covers the dongle; this file covers everything else. Add a dated row whenever a bench session settles something.

## Display: ELECROW 7 inch, 1024x600 IPS, USB touch

Checked Dec 3, 2026 on the Pi 3 running Pi OS Lite 64-bit Trixie with `vc4-kms-v3d`.

The board behind the panel is silkscreened "7inch LCD Display-D, 1024X600 IPS, USB Touch".

### Connectors

| Connector | Silkscreen | What it does |
|---|---|---|
| Full-size HDMI | Display | Video from the Pi |
| USB-C | Touch&Power | Powers the display and carries touch to the Pi as USB. The one cable does both |
| 4-pin header | Touch: 5V, D-, D+, GND | The same USB touch connection as bare pins. Lets power and data be split: power the USB-C from a 5 V converter, and run only D+, D- and GND from the header to a Pi USB port. Never join the header's 5V pin to the Pi's 5 V while the USB-C is powered from somewhere else. The header and the USB-C being wired in parallel is read from the silkscreen, not yet tested |
| 6-pin FPC | RST, VDD, GND, INT, SDA, SCL | The touch glass's I2C link to the board's own controller. Not for us |
| 3.5 mm jack | Earphone | HDMI audio out. Side entry: the opening faces the board edge next to the USB-C port, so from behind you only see its side. Works with headphones; the audio output to the van, see "Audio" |

### Video

| Fact | Value |
|---|---|
| Detection | Automatic. With a good HDMI cable the Pi reads a 256 byte EDID and lists 1024x600 first, so no `video=` override is needed in `cmdline.txt` |
| EDID monitor name | MPI7010 |
| Modes offered | 1024x600 (preferred), then 1920x1080 and others |
| Console framebuffer | 1024x600 |
| With no signal | Shows "No source", then "power saving", then turns the backlight off. That's normal, not a fault |

### Touch

| Fact | Value |
|---|---|
| USB device name | QDtech MPI5001, USB `0484:5750`. It was `/dev/input/event2` on the desktop image and `event0` on Lite; the number can change, so use `/dev/input/by-id/usb-QDtech_MPI5001_MPI5001-event-if00` to pin it |
| Axes | `ABS_X` 0 to 1024, `ABS_Y` 0 to 600, the same as the screen's pixels |
| Multi touch | `ABS_MT_SLOT` 0 to 4, so up to 5 fingers. v1 uses one (SPEC non goal) |
| Button | `BTN_TOUCH`: 1 on finger down, 0 on finger up |
| Orientation | Matches the screen: X grows left to right, Y grows top to bottom. No inversion or axis swap needed |
| Permissions | `/dev/input/event*` is `root:input`, mode 660. The Pi OS first user is already in `input` |

Corner taps, as read from the device. Taps land 20 to 40 pixels inside the true corner, which is the bezel, not a calibration problem.

| Tapped | Reported (x, y) |
|---|---|
| Top left | (20 to 43, 70 to 95) |
| Top right | (981 to 1009, 32 to 50) |
| Bottom right | (983 to 989, 580 to 595) |
| Bottom left | (23 to 24, 571 to 595) |
| Drag across the middle, left to right | (5, 339) to (1015, 326), 185 move events |

carlink-input does this now: `TouchPanel::open` finds the panel (ABS_X, ABS_Y and BTN_TOUCH), reads the maximums from the device instead of hardcoding 1024 and 600, and grabs it exclusively. `TouchTracker` turns each evdev report into a Down, Move or Up `Touch` scaled to the dongle's 0 to 10000. `invert_x` and `invert_y` stay false for this panel mounted the normal way up.

`carlink-dump --touch` forwarded touches to the dongle during a live session on Dec 3, 2026, and CarPlay responded on the panel: taps landed where touched and dragging the map tracked the finger. That session ran the full 5 minutes: 42 touches, each Down matched by an Up, 2439 video frames (25 MB, 83 KiB/s) with no frame or GStreamer errors, while the Pi stayed undervolted (0x50005) with the display's touch cable drawing from it.

### Power

With the display's USB-C plugged into a Pi USB port, the Pi powers the backlight, and on a weak supply it undervolted for the whole touch test (`get_throttled` 0x50005). On the bench we power the display from its own charger. In the car, give it its own 5 V converter, or use the header split above.

### Undervoltage in the van

Dec 12, 2026: during a normal drive the CarPlay picture flashed to the console for a moment with an undervoltage warning, then came back. That was the kernel printing `Undervoltage detected!` (crit level) to tty1, which drew over the video until the next frame. `scripts/pi-boot-tune.sh` moves kernel output to tty3 so it can't happen again on screen, but the warning itself is real: the van's 12 V to 5 V supply sagged. Look for it with `journalctl -k | grep -i volt` and in the `stats` lines (`get_throttled` other than 0x0). Bit 16 (0x10000) set means it happened since boot even if it has cleared.

### Boot time

Measured Dec 12, 2026 on the bench (Pi supply, phone already paired, wireless), in seconds after the kernel starts. Firmware adds a few seconds before that.

| Step | Stock Pi OS Lite | After `pi-boot-tune.sh` | Plus `GST_REGISTRY_UPDATE=no` |
|---|---|---|---|
| Boot finished (`systemd-analyze`) | 27.6 | 21.5 | 20.1 |
| headunit started | 18.0 | 13.0 | 13.1 |
| Video pipeline ready, dongle opened | 29.2 | 24.4 | 18.3 |
| First CarPlay frame | 42.5 | 36.2 | 25.6 |

Before the change, GStreamer rewrote its plugin cache (`~/.cache/gstreamer-1.0/registry.aarch64.bin`) during startup on every boot, which made up most of the gap between headunit starting and the pipeline being ready. The phone takes 3 to 9 s to connect and about 4 to 5 s more for the first frame; that part is the dongle and the phone.

The same day, the Pi's Wi-Fi was down because both of NetworkManager's netplan files in /etc/netplan were empty (0 bytes, written Dec 8), so it had no saved network. A file cut to zero bytes is what a power cut during a write leaves, which in a car happens at every ignition off. Rejoining with `sudo nmcli --ask dev wifi connect "<SSID>"` fixed it.

## Audio

Plan for M4, decided Dec 7, 2026 (Dec 3 had a USB adapter as the plan). Tried in the van Dec 8, 2026: the AUX jack is there, a test tone and CarPlay music play through the van's speakers, and the music dips under nav prompts as on the bench. Engine-running hum or whine is still to check.

```
Pi HDMI ──► display ──Earphone jack──3.5 mm cable──► ground loop isolator ──► Odyssey AUX jack
```

| Part | Why |
|---|---|
| The display's Earphone jack | Already there and tested. HDMI carries the sound, so no extra part on the Pi and no USB port used. `output = "hdmi"` in the config. Its opening faces the board edge, so leave room for the plug when mounting the screen |
| 3.5 mm male to male cable | From the display's jack to the van's AUX jack |
| Ground loop isolator, inline on that cable | A device powered from the van and plugged into its AUX input usually hums or whines with engine speed. The isolator breaks that loop |
| The van: 2012 Honda Odyssey AUX jack, front center console on most 2011 to 2013 trims | Press AUX (or Source until AUX shows) on the stereo. If a trim has no AUX jack, an FM transmitter on the same output is the fallback, with worse sound |

### The van's Bluetooth instead

`[audio] transfer = "bluetooth"` (command 22) has the phone send its sound straight to the van's stereo over its own Bluetooth (HandsFreeLink) instead of over USB to the Pi. Tried Dec 8, 2026: with the iPhone paired to the van and the stereo on its Bluetooth Audio source, music played, a call worked both ways on the van's speakers and hands-free mic, and Siri heard and answered through them. That route needs no AUX cable, no ground loop isolator and no USB mic. Costs: the stereo has to be on Bluetooth Audio, headunit's mixer is bypassed, and a nav prompt wasn't heard in the one try (docs/PROTOCOL.md "Bench findings"). If the phone stays on the van's Bluetooth after switching back to `usb`, reconnect the phone or disconnect it from the van's Bluetooth.

Why not the other outputs:

- **A USB audio adapter** (USB Audio Class, no driver, `output = "usb"`) is the fallback if the display path hums in the van even with the isolator, or if the display's volume or jack turn out to be a problem.
- **The Pi's own 3.5 mm jack** is PWM audio and known for hiss. Not used.

### Two streams at once

The HDMI device (`default:CARD=vc4hdmi`) takes one opener: a second `speaker-test` fails with "Device or resource busy", and there's no dmix set up for it. So headunit mixes the dongle's streams itself and holds the device with one pipeline. Stop the service before testing audio by hand.

### Display jack test

Checked Dec 3, 2026 with wired headphones in the display's Earphone jack, the Pi still undervolted (0x50005).

| Fact | Value |
|---|---|
| ALSA devices | card 0 `vc4hdmi` (HDMI, so the display's jack), card 1 `bcm2835 Headphones` (the Pi's own jack) |
| Panel audio description (ELD) | Valid: version 2, monitor MPI7010, one format: 2 channel LPCM at 32, 44.1 or 48 kHz, 16, 20 or 24 bit |
| Test | `speaker-test -D plughw:0,0 -c 2 -t sine -f 440` played a clean tone, left then right, in the right ears. No errors |
| Audio server | The desktop image runs PipeWire for the logged in user. Opening `plughw:0,0` directly still worked |

The kernel still logs `hdmi-audio-codec: HDMI: Unknown ELD version 0`, twice on this boot at about 250 s, which is likely a display hotplug or power change. It's harmless: once the panel is up the ELD reads as valid, and no forcing is needed. If audio ever goes missing, check `/proc/asound/card0/eld#0` first. The dongle sends media at 44.1 kHz stereo (decode types 1 and 2; FastCarPlay logged the same on this Pi), which the panel takes directly.

Volume: leave the Pi's output fairly high and use the van's knob day to day, which keeps the noise floor down. The dongle also sends its own volume changes in AudioData, which M4 follows.

## Microphone

Checked Dec 7, 2026: neither the Pi 3 nor the display has a mic input (the display's jack is output only), and the dongle's own mic doesn't work (docs/PROTOCOL.md "Bench findings"). So M5 needs a USB microphone on a Pi USB port: USB Audio Class, so no driver. A small clip-on or gooseneck one mounted near the visor or the top of the dash keeps road noise down. Siri can be tested on the bench by holding the CarPlay home button on the panel.

headunit opens the first capture device ALSA lists that isn't a loopback, so a USB mic works as soon as it's plugged in; set `[mic] alsa_device` to pick one. It logs `mic open` with the device it chose, and `mic audio sent this time` after each Siri press or call. Check a new mic by hand first, with the service stopped: `arecord -D plughw:CARD=<id>,DEV=0 -f S16_LE -r 16000 -c 1 -d 5 test.wav`, then play test.wav back.

To test without a mic (Dec 7, 2026): `sudo modprobe snd-aloop`, set `alsa_device = "plughw:CARD=Loopback,DEV=1"`, and play a 16 kHz mono WAV into `plughw:CARD=Loopback,DEV=0` with aplay about half a second after headunit logs `phone opened the mic`. Siri hears it as speech. snd-aloop doesn't come back after a reboot unless it's added to /etc/modules.

## headunit on the panel (M2)

Checked Dec 7, 2026: headunit running as the systemd service on Pi OS Lite, official supply, wireless phone, touch from the pinned by-id path.

| Fact | Value |
|---|---|
| Service start to video pipeline ready | About 5 s (GStreamer init on first start) |
| Dongle open to phone connected | 3.3 s |
| Dongle open to first video frame | 7.6 s, against about 25 s in the M1 runs |
| Dragging Maps | 20 to 28.5 fps, up to 1177 KiB/s |
| CPU while dragging | 1.1 to 3% for the whole system, 1.3 to 1.7% for headunit (GStreamer's decode and display threads included). Hardware decode and KMS leave the CPU almost idle |
| Still screen | 0 to 1.5 fps, 0.2% CPU. CarPlay only sends frames when the screen changes |
| Throttling | `get_throttled` 0x0 throughout |
| Touch | Taps and drags worked through headunit, as with carlink-dump |

## Video on the panel (M2 pipeline, by hand)

Checked Dec 3, 2026 on the Pi 3, before any M2 code.

| Test | Result |
|---|---|
| Recorded CarPlay .h264 through `filesrc ! h264parse ! v4l2h264dec ! kmssink` | Played on the panel, no errors |
| Live: `carlink-dump --video` into a FIFO, `gst-launch-1.0 filesrc location=<fifo> ! h264parse ! v4l2h264dec ! kmssink sync=false` reading it | Live CarPlay home screen on the panel. 90 s, 50 frames, no frame or GStreamer errors |
| CPU during the live run | 6 to 9% across 4 cores, with the Pi undervolted and held at 600 MHz the whole time |

Notes for M2:

- `kmssink` needs to be the display's DRM master. Over SSH it failed with `drmModeSetPlane failed: Permission denied`, even as root, because our Pi was flashed with Pi OS **with desktop**: lightdm runs the labwc compositor, which holds the display. Stopping lightdm (`sudo systemctl stop lightdm`) fixed it until the next reboot. The Pi was reflashed with Pi OS Lite on Dec 7, 2026, which boots to the console and leaves DRM free.
- `gst-launch-1.0` comes from `gstreamer1.0-tools`, which neither image has by default. On Lite, also install `gstreamer1.0-plugins-good` and `gstreamer1.0-plugins-bad` (v4l2h264dec and kmssink).
- CarPlay video has no fixed frame rate: a still screen sends a few frames a second, so `sync=false` shows each frame as it arrives.

## Pi reflash and FastCarPlay check (Dec 7, 2026)

Done outside this repo and handed over in notes; the facts below were rechecked on the Pi the same day.

| Fact | Value |
|---|---|
| OS | Pi OS Lite 64-bit, Debian 13 Trixie, boots to `multi-user.target`. No desktop, no lightdm |
| Power | Official Pi supply. `get_throttled` 0x0 |
| Packages | v4l-utils, gstreamer1.0-tools, -plugins-good, -plugins-bad, ffmpeg, evtest, plus FastCarPlay's build deps. Added Dec 7 for M4: gstreamer1.0-alsa (alsasink), which Lite doesn't install |
| Network | Reach it by its IP address on the LAN. avahi runs on the Pi and advertises `carplay.local`, but the Mac never resolves it, most likely because the router doesn't pass mDNS multicast between Wi-Fi clients |
| Decode test | A 1024x600 30 fps H.264 test clip through `filesrc ! h264parse ! v4l2h264dec ! kmssink` played smoothly under 10% CPU. Encode the clip with `-pix_fmt yuv420p -profile:v main`, or x264 makes 4:4:4 that the Pi can't decode |
| Our 10 minute session | `carlink-dump --touch --video <fifo>` into GStreamer on the panel: CarPlay used normally for 10 minutes (Maps, music, 135 taps) with no drop. `get_throttled` 0x0 throughout; CPU about 6% at the end with the governor idling at 600 MHz. See docs/PROTOCOL.md "Bench findings" |
| FastCarPlay | Built from github.com/niellun/FastCarPlay and run headless on KMS: CarPlay came up on the panel over wireless, classic 0x55aa55aa framing (its encryption option off), hardware decode, media audio 44.1 kHz stereo. It ignored touch: it only reads SDL mouse events, and SDL made none from the touch panel with no desktop. carlink-input reads evdev, so we don't have that problem |

## Bench lessons

| Date | Symptom | Cause |
|---|---|---|
| Dec 3, 2026 | Pi undervolted (`get_throttled` 0x50005) at idle with nothing plugged in | Phone chargers and cables that can't hold 5 V. Of three chargers, only one kept the Pi at full speed at idle, and none held it under full CPU load. Fixed on Dec 7, 2026 by the official supply (0x0) |
| Dec 3, 2026 | Pi booted (red LED solid, green flickered then quiet) but never joined Wi-Fi | One of the new micro-USB cables. The Pi 3's Wi-Fi chip drops out on low voltage before the rest of the board does. Another cable brought it back |
| Dec 3, 2026 | HDMI `disconnected`, no EDID, display says "No source", even with `video=...D` forcing output | A bad HDMI cable. The same cable gave no picture from a MacBook either. A different cable fixed it, and auto detection then worked |
| Dec 3, 2026 | Dongle powered the iPhone but never reported it | A charge-only phone cable. See docs/PROTOCOL.md "Bench findings" |
| Dec 3, 2026 | None: a 60 s carlink-dump session on the Pi worked while `get_throttled` read 0x50005 (undervolted, 600 MHz) the whole time, with the display's USB drawing from the Pi | Writing video to a file is light work. Don't read that as proof the power is fine: decoding and drawing video in M2 needs much more |
