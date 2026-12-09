//! Bench tool: open the dongle, send the boot sequence, log every message it sends back,
//! and optionally save the video and the raw traffic.
//!
//!   carlink-dump --list
//!   carlink-dump --video out.h264 --capture session.bin --seconds 60
//!
//! While it runs, type `siri` (or `s`) or `home` (or `h`) and Enter to press those buttons.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use carlink_proto::{AudioData, CarPlay, Message, Plugged};
use carlink_usb::{BootConfig, Dongle, Event};
use clap::{Parser, ValueEnum};

#[derive(Parser)]
#[command(about = "Talk to a Carlinkit dongle and log what it says")]
struct Args {
    /// Restrict to one product ID, e.g. 0x1521 for the CCPA. 0 means any.
    #[arg(long, default_value_t = 0, value_parser = parse_hex_or_dec)]
    product_id: u16,

    /// Only list attached dongles, don't open one.
    #[arg(long)]
    list: bool,

    /// Video size and frame rate to ask for in Open.
    #[arg(long, default_value_t = 1024)]
    width: u32,
    #[arg(long, default_value_t = 600)]
    height: u32,
    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// Write the H.264 from every VideoData to this file (replaced if it exists).
    /// Play it with `ffplay out.h264` or VLC.
    #[arg(long)]
    video: Option<PathBuf>,

    /// Write every frame the dongle sends, header and all, to this file (replaced if it
    /// exists). Trim it and save it as fixtures/<name>.bin for replay tests.
    #[arg(long)]
    capture: Option<PathBuf>,

    /// Stop after this many seconds. 0 runs until the dongle goes away or you hit Ctrl-C.
    #[arg(long, default_value_t = 0)]
    seconds: u64,

    /// Log VideoData and AudioData at debug instead of info, so the rest stays readable.
    #[arg(long)]
    quiet_media: bool,

    /// Don't send the Wi-Fi commands (1000, 25, then 1002), so only a wired phone can connect.
    #[arg(long)]
    no_wifi: bool,

    /// Send the touch panel's taps and drags to the dongle (Linux only). With no value it
    /// uses the first touch panel found; or give a path such as /dev/input/event2.
    #[arg(long, num_args = 0..=1, value_name = "DEVICE")]
    touch: Option<Option<PathBuf>>,

    /// Which microphone the phone should hear. `car` (command 7) means the host sends mic
    /// audio, which nothing does yet (M5). `box` (command 15) asks the dongle to use its own.
    #[arg(long, value_enum, default_value_t = Mic::Car)]
    mic: Mic,

    /// Send command 22 (audio transfer on) instead of 23. node-carplay says the phone then
    /// sends its audio to the car over Bluetooth rather than over USB to us. Untested: try it
    /// with the phone paired to the car's own Bluetooth and see where sound and calls go.
    #[arg(long)]
    audio_transfer: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mic {
    Car,
    Box,
}

impl Mic {
    fn command(self) -> u32 {
        match self {
            Mic::Car => CarPlay::CAR_MIC,
            Mic::Box => CarPlay::BOX_MIC,
        }
    }
}

/// A word typed on stdin as a button press: `siri`/`s` or `home`/`h`.
fn typed_command(line: &str) -> Option<u32> {
    match line.trim().to_ascii_lowercase().as_str() {
        "siri" | "s" => Some(CarPlay::SIRI),
        "home" | "h" => Some(CarPlay::HOME),
        _ => None,
    }
}

/// Reads button words from stdin on its own thread and sends them to the dongle. Ends at EOF,
/// so running with no terminal (stdin closed) just means no typed commands.
fn forward_typed_commands(sender: carlink_usb::MessageSender) -> Result<()> {
    std::thread::Builder::new()
        .name("stdin".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { return };
                match typed_command(&line) {
                    Some(c) => {
                        tracing::info!(command = c, "sending typed command");
                        if sender.send(Message::CarPlay(CarPlay(c))).is_err() {
                            return;
                        }
                    }
                    None if line.trim().is_empty() => {}
                    None => tracing::warn!(%line, "type siri (s) or home (h)"),
                }
            }
        })
        .context("starting the stdin thread")?;
    Ok(())
}

fn parse_hex_or_dec(s: &str) -> Result<u16, String> {
    match s.strip_prefix("0x") {
        Some(h) => u16::from_str_radix(h, 16).map_err(|e| e.to_string()),
        None => s
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string()),
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();

    if args.list {
        return list(args.product_id);
    }

    #[cfg(target_os = "linux")]
    let touch = open_touch(args.touch.as_ref())?;
    #[cfg(not(target_os = "linux"))]
    if args.touch.is_some() {
        anyhow::bail!("--touch needs Linux (evdev)");
    }
    let mut boot = BootConfig::for_panel(args.width, args.height, args.fps);
    if args.no_wifi {
        boot.wifi_band = None;
    }
    boot.mic = args.mic.command();
    if args.audio_transfer {
        boot.audio_transfer = CarPlay::AUDIO_TRANSFER_ON;
    }
    // Open the dongle before the output files. With no host it reboots every ~12 s and is only
    // on USB for ~9 s of that (docs/PROTOCOL.md), and opening a FIFO for --video blocks until
    // the reader (say gst-launch) opens the other end. Once the session is up the heartbeat
    // thread keeps the dongle alive and its messages queue while we wait here.
    let (dongle, info) = Dongle::open(args.product_id, &boot)
        .context("opening the dongle (is it plugged in, and is the udev rule installed?)")?;
    tracing::info!(?info, ?boot, "boot sequence sent, heartbeat running");
    let mut video = create(args.video.as_ref())?;
    let mut capture = create(args.capture.as_ref())?;
    #[cfg(target_os = "linux")]
    if let Some(panel) = touch {
        forward_touches(panel, dongle.sender())?;
    }
    forward_typed_commands(dongle.sender())?;

    let started = Instant::now();
    let deadline = (args.seconds > 0).then(|| started + Duration::from_secs(args.seconds));
    let mut stats = Stats::default();

    loop {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            tracing::info!("--seconds reached, stopping");
            break;
        }
        let event = match dongle.events().recv_timeout(Duration::from_millis(200)) {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match event {
            Event::Message(msg) => {
                if let Some(f) = capture.as_mut() {
                    f.write_all(&msg.encode()).context("writing capture")?;
                }
                if let (Some(f), Message::VideoData(v)) = (video.as_mut(), &msg) {
                    f.write_all(&v.h264).context("writing video")?;
                }
                stats.add(&msg);
                log(&msg, args.quiet_media);
            }
            Event::FrameError(e) => {
                stats.frame_errors += 1;
                tracing::warn!(error = %e, "bad frame");
            }
            Event::Disconnected(why) => {
                tracing::warn!(%why, "dongle went away");
                break;
            }
        }
    }

    stats.report(started.elapsed());
    Ok(())
}

#[cfg(target_os = "linux")]
type Panel = carlink_input::TouchPanel;

#[cfg(target_os = "linux")]
fn open_touch(arg: Option<&Option<PathBuf>>) -> Result<Option<Panel>> {
    let Some(path) = arg else {
        return Ok(None);
    };
    let panel = Panel::open(path.as_deref(), false, false).context("opening the touch panel")?;
    tracing::info!(path = %panel.path.display(), name = %panel.name, range = ?panel.range, "touch panel grabbed");
    Ok(Some(panel))
}

/// Reads the panel on its own thread and sends each touch to the dongle. The thread blocks on
/// the panel, so it isn't joined; it ends when the process does or the dongle goes away.
#[cfg(target_os = "linux")]
fn forward_touches(mut panel: Panel, sender: carlink_usb::MessageSender) -> Result<()> {
    std::thread::Builder::new()
        .name("touch".into())
        .spawn(move || {
            loop {
                let touches = match panel.read() {
                    Ok(t) => t,
                    Err(e) => {
                        return tracing::warn!(error = %e, "touch panel read failed, touch off");
                    }
                };
                for t in touches {
                    match t.action {
                        carlink_proto::TouchAction::Move => tracing::debug!(?t, "touch"),
                        _ => tracing::info!(action = ?t.action, t.x, t.y, "touch"),
                    }
                    if sender.send(Message::Touch(t)).is_err() {
                        return;
                    }
                }
            }
        })
        .context("starting the touch thread")?;
    Ok(())
}

fn list(only: u16) -> Result<()> {
    let found = carlink_usb::find_dongles(only)?;
    if found.is_empty() {
        println!(
            "No Carlinkit dongle found. Check `lsusb` for 1314:1520 or 1314:1521 and the udev rule."
        );
    }
    for d in found {
        println!(
            "{:04x}:{:04x} bus {} addr {} {:?}",
            carlink_usb::VENDOR_ID,
            d.product_id,
            d.bus,
            d.address,
            d.product
        );
    }
    Ok(())
}

fn create(path: Option<&PathBuf>) -> Result<Option<File>> {
    path.map(|p| File::create(p).with_context(|| format!("creating {}", p.display())))
        .transpose()
}

/// One line per message: type, code, payload length, and the fields worth seeing.
fn log(msg: &Message, quiet_media: bool) {
    let kind = msg.msg_type();
    let code = u32::from(kind);
    let len = msg.payload().len();
    match msg {
        Message::VideoData(v) if quiet_media => {
            tracing::debug!(?kind, code, len, v.width, v.height, v.flags, "video")
        }
        Message::AudioData(_) if quiet_media => tracing::debug!(?kind, code, len, "audio"),
        Message::VideoData(v) => tracing::info!(
            ?kind,
            code,
            len,
            v.width,
            v.height,
            v.flags,
            v.unknown_3,
            v.unknown_4,
            "video"
        ),
        Message::AudioData(a) => tracing::info!(
            ?kind,
            code,
            len,
            a.decode_type,
            format = ?AudioData::format(a.decode_type),
            a.volume,
            a.audio_type,
            "audio"
        ),
        Message::SoftwareVersion(v) => {
            tracing::info!(?kind, code, len, version = v.version(), "dongle firmware")
        }
        Message::Plugged(p) => tracing::info!(
            ?kind,
            code,
            len,
            p.phone_type,
            carplay = p.phone_type == Plugged::CARPLAY,
            wifi = ?p.wifi,
            "phone plugged in"
        ),
        Message::Open(o) => tracing::info!(?kind, code, len, ?o, "dongle echoed Open"),
        Message::CarPlay(c) => tracing::info!(?kind, code, len, command = c.0, "command"),
        Message::Unknown { payload, .. } => {
            let head = &payload[..payload.len().min(32)];
            tracing::info!(?kind, code, len, head = ?head, text = %printable(head), "unmodelled")
        }
        _ => tracing::info!(?kind, code, len, "message"),
    }
}

/// Many unmodelled messages are JSON or ASCII; show it when it is.
fn printable(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}

#[derive(Default)]
struct Stats {
    by_code: BTreeMap<u32, (u64, u64)>,
    video_bytes: u64,
    frame_errors: u64,
}

impl Stats {
    fn add(&mut self, msg: &Message) {
        let entry = self.by_code.entry(msg.msg_type().into()).or_default();
        entry.0 += 1;
        entry.1 += msg.payload().len() as u64;
        if let Message::VideoData(v) = msg {
            self.video_bytes += v.h264.len() as u64;
        }
    }

    fn report(&self, elapsed: Duration) {
        tracing::info!(seconds = elapsed.as_secs_f32(), "summary");
        for (code, (count, bytes)) in &self.by_code {
            let kind = carlink_proto::MessageType::from(*code);
            tracing::info!(code, ?kind, count, bytes, "  received");
        }
        let secs = elapsed.as_secs_f64().max(0.001);
        tracing::info!(
            video_bytes = self.video_bytes,
            video_kib_per_s = (self.video_bytes as f64 / 1024.0 / secs) as u64,
            frame_errors = self.frame_errors,
            "  totals"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_words_map_to_button_commands() {
        assert_eq!(typed_command("siri"), Some(CarPlay::SIRI));
        assert_eq!(typed_command(" s\n"), Some(CarPlay::SIRI));
        assert_eq!(typed_command("HOME"), Some(CarPlay::HOME));
        assert_eq!(typed_command("h"), Some(CarPlay::HOME));
        assert_eq!(typed_command(""), None);
        assert_eq!(typed_command("reboot"), None);
    }
}
