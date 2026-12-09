# Carlinkit dongle protocol notes

Everything we know, where it came from, and how sure we are. When code in carlink-proto uses a fact, the fact should be here with its source. When M1 captures confirm or contradict something, update the status column.

## Sources

pycarplay (MIT, Python, 2019) has the clearest layout in its protocol.py: https://github.com/electric-monk/pycarplay
FastCarPlay (GPL-3.0, C++, targets Pi Zero 2W) supports the newer encrypted framing: https://github.com/niellun/FastCarPlay
carlinkit-cxx (Apache-2.0, C++, Pi 4 and 5) does V4L2 to KMS zero copy: https://github.com/jwinarske/carlinkit-cxx
node-carplay (MIT, TypeScript), the driver inside react-carplay: https://github.com/rhysmorgan134/node-carplay
Hudiy forum (product IDs): https://hudiy.eu/community/viewtopic.php?p=381

Versions read for M1 (Dec 2, 2026), plus node-carplay `src/node/CarplayNode.ts` at the same commit on Dec 7, 2026 for the key frame request: pycarplay 8d9a313 (`protocol.py`, `link.py`, `teslabox.py`), FastCarPlay f483456 (`src/protocol/connection.cpp`, `message.h`, `protocol_const.h`), node-carplay 670f19e (`src/modules/DongleDriver.ts`, `messages/*.ts`). carlinkit-cxx was not needed for M1 and hasn't been read yet. FastCarPlay was read for facts only; none of its code is copied.

In the tables below, "pyc" is pycarplay, "FCP" is FastCarPlay and "node" is node-carplay. "cap" is a capture from our own dongle on Dec 3, 2026: a CPC200-CCPA (1314:1521) reporting productType A15W, hwVersion YMA0-WN16-0003, firmware 2026.07.31.1733OHY, talking to carlink-dump on macOS, and later the same day on the Pi 3, with an iPhone connected over wireless CarPlay. "Bench findings" below has the details, and fixtures/ccpa-a15w-wireless.bin is a trimmed, redacted copy.

## USB

| Fact | Value | Source | Status |
|---|---|---|---|
| Vendor ID | 0x1314 ("Magic Communication Tec. Auto Box") | FastCarPlay README, carlinkit-cxx | sourced |
| CCPA product ID | 0x1521 (decimal 5409) | Hudiy forum (productId 5409 for CPC200-CCPA), carlinkit-cxx lists 1521 | sourced |
| Autokit and CCPM product ID | 0x1520 (decimal 5408) | Hudiy forum, FastCarPlay example, pyc link.py | sourced |
| Configuration | 1 | FCP `link()` sets config 1, node `selectConfiguration(1)`, pyc `set_configuration()` (the first one) | confirmed (cap) |
| Interface | 0, alt setting 0 | pyc, FCP, node all use interface 0 | confirmed (cap) |
| Endpoints | one bulk IN, one bulk OUT on interface 0; every host finds them by direction from the descriptors, none hardcodes the address | pyc link.py, FCP `link()`, node `initialise()` | confirmed (cap): IN 0x81, OUT 0x01 |
| Reset before use | pyc and FCP reset the device before claiming; node doesn't | pyc link.py, FCP `link()` | sourced, see "Disagreements" |
| Clear halt | pyc clears halt on both endpoints after finding them | pyc link.py | sourced |
| Writes | header and payload go out as two separate bulk transfers | pyc `send_message`, FCP `writeLoop` | sourced |
| Max payload FCP accepts | 2 MiB; it treats anything larger as a bad header | FCP message.h | sourced, a sanity limit, not a protocol rule |

## Framing

Every message is a 16 byte little endian header followed by the payload.

| Offset | Field |
|---|---|
| 0 | magic, 0x55aa55aa |
| 4 | payload length in bytes |
| 8 | message type |
| 12 | message type XOR 0xffffffff |

Source: pycarplay protocol.py, matching FCP and node. Newer firmware can switch to an encrypted framing with magic 0x55bb55bb (FastCarPlay README). FCP only turns that on when the host asks for it by sending type 240 with a seed, so a host that never sends 240 should keep getting 0x55aa55aa. We don't support it; carlink-proto returns `ProtoError::Encrypted` so it fails loudly.

## Message types

| Code | Name | Direction | Payload | Source | Status |
|---|---|---|---|---|---|
| 1 | Open | both | 7 x u32: width, height, fps, format (5), packet max (49152), ibox version (2), phone work mode (2). The dongle echoes it back when it accepts (node `Opened`, pyc waits for it). It can also send type 1 with an empty payload before the real echo (cap) | pyc, FCP `Init`, node `SendOpen`, cap | confirmed (cap): echo is byte for byte what we sent |
| 2 | Plugged | dongle to host | u32 phone type, then optionally u32 wifi flag (payload is 8 bytes when present) | pyc, node | sourced |
| 3 | Phase (node), State (FCP) | dongle to host | one u32. cap saw 7 right after Plugged and 8 just before video started | node, FCP, cap | values seen, meanings unknown, kept raw |
| 4 | Unplugged | dongle to host | none | pyc, node | sourced |
| 5 | Touch | host to dongle | u32 action (Down 14, Move 15, Up 16), u32 x, u32 y, u32 0; x and y scaled 0 to 10000 | pyc, node | sourced |
| 6 | VideoData | dongle to host | 5 x u32 (width, height, flags, unknown, unknown), then H.264 Annex B | pyc; FCP skips the same 20 bytes; cap | confirmed (cap): width 1024, height 600, flags 3, `unknown_3` grows by about 33 per frame at 30 fps so looks like a millisecond timestamp, `unknown_4` 0 |
| 7 | AudioData | both | u32 decode type, f32 volume, u32 audio type, then by length: 1 byte = audio command, 4 bytes = f32 ramp duration for a volume change, anything else = PCM. See "Audio streams" | pyc, node, FCP offset 12, cap | parsed |
| 8 | CarPlay (pyc), Command (node), Control (FCP) | both | one u32 command or button, see "Commands" | pyc, node, FCP | sourced |
| 9 | LogoType (node) | ? | not read | node, FCP `CMD_UNKNOWN_9` | unknown |
| 10 | BluetoothAddress (pyc), AppInfo (FCP) | ? | pyc: 17 char ASCII string | pyc, FCP | sourced, names disagree, not needed wired |
| 12 | BluetoothPIN | host to dongle | 4 char ASCII string | pyc | sourced, not needed wired |
| 13 | BluetoothDeviceName | dongle to host | NUL terminated ASCII; cap: "AutoKit-1205" | node, FCP, cap | seen, not parsed |
| 14 | WifiDeviceName | dongle to host | NUL terminated ASCII; cap: same name as 13 | node, FCP, cap | seen, not parsed |
| 15 | DisconnectPhone | ? | not read | node | unknown |
| 18 | BluetoothPairedList | dongle to host | cap: one NUL byte when nothing is paired; otherwise per phone a 17 char Bluetooth address then its name, newline separated, NUL terminated | node, FCP, cap | seen, not parsed |
| 20 | ManufacturerInfo | host to dongle | 2 x u32; pyc sends (0, 0) | pyc | sourced, we don't send it |
| 21 | CloseDongle | ? | not read | node | unknown |
| 23 | MultiTouch | host to dongle | per touch f32 x, f32 y, u32 action, u32 id | pyc | sourced, non goal |
| 24 | ? | dongle to host | cap: u32 6, then a NUL terminated `hicar://car/connect?devicename=...&mac=...&moduleid=...&ability=6&pin=...` URL, sent several times at boot. Looks like a HiCar pairing offer; the pin changes each boot | cap | unknown, kept raw |
| 25 | BoxSettings (node), JSON control (FCP) | both | JSON text. Host to dongle: settings (node, FCP; we don't send it). Dongle to host (cap): box info (`uuid`, `productType`, `hwVersion`, `supportLinkType`, `WiFiChannel`, `DevList` of paired phones), then phone info once one connects (`MDLinkType`, `MDModel`, `MDOSVersion`, `btMacAddr`, `btName`, `cpuTemp`) | node, FCP, cap | seen, not parsed |
| 35 | ? | dongle to host | cap: 17 char Bluetooth address of the phone, as it starts connecting | cap | unknown, kept raw |
| 36 | ? | dongle to host | cap: same address, about 3 s later | cap | unknown, kept raw |
| 37 | ? | dongle to host | cap: empty, once, after the media messages | cap | unknown, kept raw |
| 38 | ? | dongle to host | cap: empty, at boot | cap | unknown, kept raw |
| 42 | MediaData | dongle to host | cap: u32 1, then NUL terminated JSON (`MediaSongName`, `MediaArtistName`, `MediaAPPName`, `MediaSongPlayTime`, `MediaPlayStatus` and so on) | node, FCP, cap | seen, not parsed |
| 153 | SendFile | host to dongle | see "SendFile" | pyc, FCP, node | sourced |
| 162 | DayNight | host to dongle | JSON `{"DayNightMode":N}` | FCP | sourced, we don't send it |
| 163 | ? | dongle to host | cap: 492 bytes of base64 text, once, after the phone connects | cap | unknown, kept raw, redacted in fixtures |
| 170 | Heartbeat | host to dongle | none | pyc, FCP, node | sourced |
| 204 | SoftwareVersion | dongle to host | ASCII; pyc pads to 32 bytes with NULs, node reads it all as ASCII | pyc, node | sourced |
| 240 | Encryption | host to dongle | u32 seed; turns on 0x55bb55bb framing | FCP | sourced, we never send it |

Anything not in this table parses as `Message::Unknown` with its raw payload.

## Plugged phone types

| Value | Phone | Source |
|---|---|---|
| 1 | Android mirror | node |
| 3 | CarPlay | node |
| 4 | iPhone mirror | node |
| 5 | Android Auto | node |
| 6 | HiCar | node |

## Commands (type 8 payload)

Only the ones we use or log. The full lists are in pyc `CarPlay.Value` and node `CommandMapping`.

| Value | Meaning | Source |
|---|---|---|
| 1 | Start recording: the phone opened the mic (Siri or a call) and wants mic audio from the host | node, cap |
| 2 | Stop recording | node, cap |
| 5 | Siri button. Our dongle answers with command 1, but the phone showed no Siri on screen (cap) | pyc, node, FCP, cap |
| 7 | Use the car's (host's) microphone | pyc, node, FCP |
| 12 | Ask for a video key frame. node-carplay's CarplayNode sends it every 5 s (`frameInterval` 5000) after a CarPlay Plugged; headunit sends it from Open and every 5 s, since a carried-over session sends no Plugged. Fixed the black panel on Dec 7, 2026 (cap) | node, cap |
| 15 | Use the dongle's microphone | node, FCP (micType 2) |
| 22 | Audio transfer on: phone sends audio to the car over Bluetooth, not over USB. Works on our dongle in the van (Dec 8, 2026, see below). headunit sends it with `[audio] transfer = "bluetooth"`; `carlink-dump --audio-transfer` sends it in place of 23 | node, FCP, cap |
| 23 | Audio transfer off: audio comes over USB (node calls this the default) | node, FCP |
| 24, 25 | Wi-Fi 2.4 GHz, 5 GHz | node, FCP |
| 200 | Home button | pyc, node, FCP |
| 500 | ? Sent by the dongle once the phone is connected | cap |
| 1000 | pyc SupportWifi, node wifiEnable. The dongle also sends it to us at boot | pyc, node, cap |
| 1001 | ? Sent by the dongle along with the paired list | cap |
| 1002 | node wifiConnect, FCP autoconnect. Our dongle won't connect to a paired phone without it | node, FCP, cap |
| 1003, 1004, 1007, 1008, 1009 | ? Sent by the dongle while the wireless phone connects | cap |

Type 8 also arrived once with a 24 byte payload (u32 4, then the phone's Bluetooth address and two more bytes), so not every type 8 is a single u32. carlink-proto keeps that one as `Unknown`.

## Audio decode types

| decode_type | Format |
|---|---|
| 1, 2 | 44100 Hz stereo 16 bit |
| 3 | 8000 Hz mono |
| 4 | 48000 Hz stereo |
| 5 | 16000 Hz mono |
| 6 | 24000 Hz mono |
| 7 | 16000 Hz stereo |

Source: pycarplay protocol.py. FastCarPlay on our Pi also logged media audio at 44.1 kHz stereo (Dec 7, 2026).

## Audio streams

From a capture on Dec 7, 2026 (fixtures/ccpa-a15w-audio.bin: every control message in order, plus one PCM message per stream and format with the samples zeroed), checked against pycarplay and node-carplay's names.

`audio_type` picks the stream. The two kinds of stream play at the same time, so the host has to mix them.

| audio_type | Stream | Seen carrying |
|---|---|---|
| 1 | Main | Music (decode 2, 44.1 kHz stereo, 11520 byte chunks, 65 ms each) and Siri's voice (decode 5, 16 kHz mono, 960 byte chunks, 30 ms each). The format can change between chunks on the same stream |
| 2 | Navigation | Spoken turn prompts (decode 2, 44.1 kHz stereo) |

A 1 byte payload is an audio command for that stream:

| Value | Meaning | Source |
|---|---|---|
| 1 | Output start | node, cap |
| 2 | Output stop | node, cap |
| 3 | Input config (before mic audio is wanted; Siri) | node, cap |
| 4, 5 | Phone call start, stop. Call audio is decode 5, 16 kHz mono, on the main stream | node, cap |
| 6 | Navigation start | node, cap |
| 7 | Navigation stop. A few hundred ms of PCM can still follow | node, cap |
| 8 | Siri start | node, cap |
| 9 | Siri stop | node, cap |
| 10 | Media start | node, cap |
| 11 | Media stop | node, cap |
| 12, 13 | Alert start, stop: the ringtone of an incoming call, 44.1 kHz stereo on the main stream | node, cap |
| 14 | ? About 1 s before an incoming call's media stop and alert start | cap |
| 16 | ? On the nav stream after each prompt, just before Output stop | cap |

A 4 byte payload is a volume change: the header's `volume` is the target level (0.0 to 1.0) and the 4 bytes are an f32 ramp time in seconds. Seen only as ducking: on the main stream, volume 0.2 over 0.5 s just before each nav prompt, then 1.0 over 0.5 s as it ends. In every PCM and command message `volume` was 0.0, so it means nothing outside volume changes. The phone's volume buttons do nothing in CarPlay; the van's knob is the volume control.

Commands 506 and 507 (type 8) came around nav prompts; meaning unknown. Command 1010 (type 8) arrived once as the phone connected; meaning unknown.

An incoming call, answered on the panel (Dec 7, 2026, headunit on the Pi): audio command 14, media stop, alert start (ringtone), then on answer call start, alert stop, input config, and command 1 asking the host for mic audio; the caller's voice came as 16 kHz mono. Moving the call to the iPhone (Audio, then iPhone, on the phone's call screen) sent call stop and command 2: the call leaves CarPlay entirely and the phone's own speaker and mic carry it. Until M5 supplies a mic, that's how to talk on a call.

Mic audio goes the other way as AudioData too (node-carplay SendAudio): `decode_type` 5, `volume` 0.0, `audio_type` 3, then 16 kHz mono S16LE PCM. headunit sends it only between command 1 and command 2. Checked Dec 7, 2026: a recorded "What time is it?" played into an ALSA loopback that headunit used as its mic reached the phone, and Siri answered it through the panel's audio. Siri closes the mic (command 2) on its own 5 to 7 s after it opens, whether or not it heard anything.

Audio transfer in the van (Dec 8, 2026, carlink-dump `--audio-transfer` on the Pi, iPhone paired to the 2012 Odyssey's HandsFreeLink, stereo on its Bluetooth Audio source). With command 22 sent at boot, music still came over USB at first; it stopped coming over USB once the stereo was switched to Bluetooth Audio, and played from the van. A call went both ways through the van's speakers and hands-free mic, and Siri heard a question through the van's mic and answered through its speakers, though the host sent no mic audio. Some things still came over USB: around a nav prompt, the nav start, output start and the 0.2 ducking volume (but no nav PCM, and no prompt was heard from the van), and about 2.5 s of 16 kHz mono on the main stream with command 1 then 2, during the Siri test or the call. After carlink-dump exited and headunit started again with command 23, the session carried over and music kept playing over the van's Bluetooth with no PCM over USB: 23 sent on a carried-over session didn't move it back. Whether a fresh phone connection with 23 does is untested.

Siri doesn't duck the music: the phone pauses it (Media stop, 11) when Siri starts and resumes it (Media start, 10) after Siri stop. Confirmed by ear through headunit on Dec 7, 2026, along with the ducking under nav prompts.

## SendFile

All three hosts agree on the payload:

| Field | Encoding |
|---|---|
| name length | u32, counts the trailing NUL |
| name | ASCII path, NUL terminated |
| content length | u32 |
| content | raw bytes |

Integer files hold one u32 little endian. String files hold the ASCII bytes with no NUL, and pyc, FCP and node all refuse strings longer than 16 bytes.

## Boot sequence

### What each host sends

| File or message | pyc | FCP | node |
|---|---|---|---|
| `/tmp/screen_dpi` (u32) | 160 | its setting, if above 0 | 160 by default |
| 21 Android helper blobs into `/tmp/` (adb, libscreencap*.so, HWTouch.dex and so on, pulled from the vendor APK) | yes, before Open | no | no |
| `/etc/android_work_mode` (u32) | no | 1 | only if enabled |
| Open | after the files above | after the files above | right after dpi |
| JSON settings (type 25) | no | yes | yes (`SendBoxSettings`) |
| DayNight JSON (type 162) | no | yes | no |
| `/tmp/night_mode` (u32) | 0 | 0 day, 1 night, 2 auto | 0 or 1 |
| `/tmp/charge_mode` (u32) | 0 | 2, or 0 for "weak charge" | 1 |
| `/etc/box_name` (string) | "Teslabox" | "CarPlay" | "nodePlay" |
| `/tmp/hand_drive_mode` (u32) | 0 left, 1 right | 0 left, 1 right | 0 left |
| ManufacturerInfo (0, 0) | yes | no | no |
| Mic command (7 or 15) | no | yes | yes |
| Wi-Fi commands (1000, 24 or 25, then 1002) | no | 24 or 25, 1002 if autoconnect | 1000, 24 or 25, then 1002 a second later |
| Audio transfer command (22 or 23) | no | yes | yes |
| Heartbeat | every 2 s from its own thread | only when nothing else was sent for 3 s | every 2 s |

pyc is the odd one out on timing: it sends dpi, the blobs and Open once a second until the dongle echoes Open, and only then sends ManufacturerInfo, night mode, hand drive, charge mode and box name. FCP and node send everything in one go.

### What we send (carlink-usb `BootConfig`)

1. `/tmp/screen_dpi` = 160. All three.
2. Open with the panel's width, height and fps, then format 5, packet max 49152, ibox 2, work mode 2. All three.
3. `/tmp/night_mode` = 0. All three agree that 0 is day.
4. `/tmp/hand_drive_mode` = 0, left hand drive. All three.
5. `/tmp/charge_mode` = 2. The sources disagree (see below).
6. `/etc/box_name` = "carplay-pi3". All three send a name of 16 bytes or less.
7. Command 7, use the car's microphone. FCP and node. M5 needs this.
8. Command 23, audio over USB. FCP and node.
9. Command 1000, Wi-Fi enable, then command 25, 5 GHz. node. Left out when `BootConfig::wifi_band` is `None`.
10. Heartbeat every 2 seconds from then on. pyc and node.
11. One second after the boot sequence, command 1002, Wi-Fi connect. node waits the same second; FCP sends it when autoconnect is on.

We leave out the Android blobs, `android_work_mode`, the JSON settings, DayNight and ManufacturerInfo. The blobs are Android screen mirroring tools. ManufacturerInfo is the one we drop with no known purpose (pyc sends it, the other two don't).

We first left out the Wi-Fi commands too, following pyc. On our dongle that meant no phone ever connected: once the iPhone was paired, the dongle waited for 1002, and within 4 seconds of getting 1000, 25 and 1002 the phone connected over wireless CarPlay and video started (cap). We haven't yet tested which of the three it needs or whether a wired phone needs any of them; `carlink-dump --no-wifi` leaves them out for that test.

### Disagreements and open questions

| Question | What the sources say | What we did | How M1 settles it |
|---|---|---|---|
| charge_mode value | pyc 0, node 1, FCP 2 (its code comment says 0 is "weak charge") | 2, so we don't ask for weak charging. It's a `BootConfig` field, easy to change | With 2, a wired iPhone charged (cap). 0 not tried yet. No source has a value that turns charging off |
| Reset before claiming | pyc and FCP reset, node doesn't | No reset, because on Linux a reset can make the device re-enumerate and drop our handle. We do set configuration 1 if the device isn't already in it | If the dongle ignores Open on a warm replug, try a reset |
| Heartbeat timing | 2 s fixed (pyc, node), 3 s when idle (FCP) | 2 s fixed | Settled: 2 s fixed kept sessions up for 90 s (cap) |
| Type 10 name | BluetoothAddress (pyc), AppInfo (FCP) | Not used; logged as unknown | Capture |
| Does the dongle echo Open? | node parses it as `Opened`, pyc waits for it | carlink-dump logs it | Settled: yes, byte for byte, within a second (cap) |
| Video SPS/PPS | Not documented | Nothing; H.264 written as received | Settled: the first VideoData starts with an SPS NAL (0x27) and the stream decodes in ffmpeg with no errors, so SPS/PPS come in band (cap) |

## Bench findings (cap, Dec 3, 2026)

- **The dongle reboots after a session.** When the host stops (closes the device, no more heartbeats), the dongle drops off USB and comes back about 10 to 30 seconds later with a new address. The very first session after we sent a new `box_name` also dropped after about 2 seconds, with our writes timing out first. A host that reconnects has to wait for the dongle to come back rather than treat the drop as fatal.
- **With no host, it keeps rebooting.** On the Pi, with nothing talking to it, the dongle dropped off USB every 12 to 13 seconds for at least 4 minutes straight: on USB about 9 seconds, gone about 4. Opening a session while it was up stopped the loop, and it stayed up for 40 s and 5 minute sessions. So a host has to open it within that 9 second window and retry if it misses, and anything slow before the open (we hit a FIFO for `--video` waiting on GStreamer to start) can make it miss. carlink-dump now opens the dongle before its output files. On the Mac between sessions it rebooted far less often (16 times in 25 minutes), so the rate may depend on power or on what the dongle is doing; not settled.
- **A session can still drop.** One 10 minute live session on the Pi lost the dongle after 3 minutes: five bulk IN reads failed with EPROTO ("hardware fault or protocol violation") within a millisecond, then the kernel logged a USB disconnect 140 ms later and the dongle rebooted twice. The Pi was undervolted the whole time, so a brownout is the first suspect, but a later 5 minute session on the same power ran clean with heavy video (2439 frames, 83 KiB/s), so it isn't simply load. On Dec 7, 2026 a full 10 minute session on the official supply (`get_throttled` 0x0 throughout) ran clean: no read errors, no USB disconnect in the kernel log. So power was the likely cause; it hasn't recurred since.
- **A 10 minute session carries real load.** Dec 7, 2026, Pi on Lite and the official supply, video to the panel, touch on, music playing: 5753 VideoData (95 MB, 154 KiB/s), 9810 AudioData (101 MB, about 168 KB/s, so audio comes over USB as well as video), 1217 type 42 MediaData (about 2 a second while music plays), 21 commands, 135 touches each Down matched by an Up. No frame errors and no GStreamer errors.
- **This dongle has no working mic of its own.** Dec 7, 2026: with command 15 (use the dongle's mic) in place of 7 at boot, holding the CarPlay home button on the panel brought Siri up, and the dongle sent command 1 about a second into the press and command 2 5 to 7 seconds later. Siri heard nothing. So the host must supply mic audio (M5), whichever mic command is sent.
- **Siri from the host button vs the screen.** Sending command 5 got command 1 back within 0.5 s, then command 2 after about 62 s, but no Siri appeared on the panel. Holding the on-screen home button worked every time. Retest command 5 once mic audio flows; the phone may be waiting for sound before it shows anything.
- **A carried-over session never shows video.** Dec 7, 2026: after headunit restarted, the dongle kept the phone's session, sent VideoData within a millisecond of Open, and sent no Plugged. With no key frame the decoder drew nothing: the panel stayed on the Linux console while about 9 fps of video arrived. Restarting headunit didn't help; power-cycling the Pi (and so the dongle) did. Fixed the same day: headunit now sends command 12 (key frame request) at Open and every 5 s, and after a restart into a carried-over session the panel showed CarPlay within seconds.
- **Touch works as documented.** Touch (type 5) from the panel, scaled to 0 to 10000 with actions Down 14, Move 15, Up 16, drove the CarPlay UI on the Pi: taps opened apps and drags moved the map.
- **Stale messages at boot.** Right after Open the dongle can send a burst of messages queued from before: repeated type 24 URLs, type 18, type 38 and an empty type 1. Only the 28 byte type 1 is the real Open echo.
- **The box name we send isn't what it advertises.** The dongle still called itself "AutoKit-1205" over Bluetooth and Wi-Fi (types 13 and 14) after we sent `/etc/box_name` = "carplay-pi3".
- **Phone connection order with Wi-Fi on:** command 1003, type 35, type 25 (phone info), type 36, commands 1007, 1001, 1004, then Plugged (phone type 3, wifi 1), type 3 = 7, command 1009, command 500, type 163, type 3 = 8, then VideoData about 25 seconds after Plugged.
- **A charge-only cable looks like a dead dongle.** With a cable that charged the phone but carried no data, the dongle never listed the phone (`DevList` empty, type 18 a single NUL) and sent nothing when it was replugged.
- **Video rate is uneven.** CarPlay sends frames when the screen changes: 60 to 155 frames in 30 to 60 seconds on a still home screen, 16 to 23 KiB/s.
- **The Pi 3 behaves the same as the Mac.** carlink-dump on the Pi (Pi OS 64-bit Trixie, desktop image, dongle on the Pi's USB, built with scripts/build-pi.sh) got the same message sequence step for step: Open echo at 1 s, phone connected over wireless 4.2 s after start, then 155 VideoData (1.4 MB, 1024x600 High profile) in 60 s with no frame errors, no write errors and no ffmpeg decode errors. The Pi was undervolted and held at 600 MHz for the whole run (see docs/HARDWARE.md), so writing video to a file doesn't need much CPU. The kernel log also showed the dongle re-enumerating (device 7 to 8) 3 seconds before we opened it. A second 90 s run piped the video straight into GStreamer and showed live CarPlay on the panel (docs/HARDWARE.md, "Video on the panel").
