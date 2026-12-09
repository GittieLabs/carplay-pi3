//! The head unit: open the dongle, show its video on the panel, send touches back, and keep
//! doing that across dongle reboots. Runs under systemd (deploy/carplay-headunit.service).

mod audio;
mod config;
mod mic;
mod stats;
mod video;

use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use carlink_proto::{CarPlay, Message, Plugged};
use carlink_usb::{BootConfig, Dongle, Event, MessageSender};
use clap::Parser;

use audio::Audio;
use config::Config;
use mic::Mic;
use stats::Reporter;
use video::{KEY_FRAME_INTERVAL, KeyFrameRequests, Video};

#[derive(Parser)]
#[command(about = "CarPlay head unit for a Raspberry Pi and a Carlinkit dongle")]
struct Args {
    /// Path to headunit.toml
    #[arg(long, default_value = "config/headunit.example.toml")]
    config: PathBuf,
}

/// How often to log CPU, fps and throttling.
const STATS_EVERY: Duration = Duration::from_secs(10);
/// How often to retry opening the dongle. With no host it is on USB for only ~9 s of every
/// ~12 s (docs/PROTOCOL.md "Bench findings"), so retry well inside that window.
const OPEN_RETRY: Duration = Duration::from_millis(500);

/// The running session's sender, or `None` between sessions. The touch thread sends through
/// it, so touches go to whichever dongle session is current.
type CurrentSender = Arc<Mutex<Option<MessageSender>>>;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    let raw = std::fs::read_to_string(&args.config)
        .with_context(|| format!("reading {}", args.config.display()))?;
    let cfg = Config::parse(&raw).with_context(|| format!("parsing {}", args.config.display()))?;
    tracing::info!(?cfg, "starting");

    let mut boot = BootConfig::for_panel(cfg.display.width, cfg.display.height, cfg.display.fps);
    if !cfg.dongle.wireless {
        boot.wifi_band = None;
    }
    boot.audio_transfer = cfg.audio.transfer.command();

    let current: CurrentSender = Arc::new(Mutex::new(None));
    #[cfg(target_os = "linux")]
    touch::start(&cfg.touch, current.clone())?;
    #[cfg(not(target_os = "linux"))]
    tracing::warn!(device = ?cfg.touch.device(), "touch needs Linux (evdev), so it's off");

    let mut video = Video::start();
    let audio = Audio::start(cfg.audio.device());
    let mic = Mic::start(cfg.mic.device(), current.clone());
    let mut stats = Reporter::new(STATS_EVERY);
    loop {
        let dongle = open_dongle(&cfg, &boot, &mut stats);
        set_current(&current, Some(dongle.sender()));
        run_session(&dongle, &mut video, &audio, &mic, &mut stats);
        mic.session_ended();
        set_current(&current, None);
        drop(dongle);
        tracing::info!("waiting for the dongle to come back");
    }
}

fn set_current(current: &CurrentSender, sender: Option<MessageSender>) {
    match current.lock() {
        Ok(mut g) => *g = sender,
        Err(poisoned) => *poisoned.into_inner() = sender,
    }
}

/// Keep trying until the dongle opens. Never gives up: in the car there's nothing better to do.
fn open_dongle(cfg: &Config, boot: &BootConfig, stats: &mut Reporter) -> Dongle {
    let started = Instant::now();
    let mut last_note = Instant::now();
    loop {
        match Dongle::open(cfg.dongle.product_id, boot) {
            Ok((dongle, info)) => {
                tracing::info!(
                    ?info,
                    waited_s = started.elapsed().as_secs(),
                    "dongle opened"
                );
                return dongle;
            }
            Err(e) => {
                if last_note.elapsed() >= Duration::from_secs(30) {
                    tracing::info!(error = %e, waited_s = started.elapsed().as_secs(), "still waiting for the dongle");
                    last_note = Instant::now();
                } else {
                    tracing::debug!(error = %e, "dongle not ready");
                }
            }
        }
        stats.tick();
        std::thread::sleep(OPEN_RETRY);
    }
}

/// Handle one dongle session until it goes away.
fn run_session(dongle: &Dongle, video: &mut Video, audio: &Audio, mic: &Mic, stats: &mut Reporter) {
    let opened = Instant::now();
    let mut first_frame = true;
    let mut key_frames = KeyFrameRequests::new(opened, KEY_FRAME_INTERVAL);
    loop {
        stats.tick();
        video.check();
        if key_frames.due(Instant::now())
            && let Err(e) = dongle.send(Message::CarPlay(CarPlay(CarPlay::FRAME)))
        {
            tracing::debug!(error = %e, "key frame request not sent");
        }
        let event = match dongle.events().recv_timeout(Duration::from_millis(200)) {
            Ok(e) => e,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match event {
            Event::Message(Message::VideoData(v)) => {
                if first_frame {
                    tracing::info!(
                        after_s = opened.elapsed().as_secs_f32(),
                        v.width,
                        v.height,
                        "first video frame"
                    );
                    first_frame = false;
                }
                stats.video.frame(v.h264.len());
                video.push(&v.h264);
            }
            Event::Message(Message::AudioData(a)) => audio.handle(&a),
            Event::Message(Message::Plugged(p)) => tracing::info!(
                after_s = opened.elapsed().as_secs_f32(),
                carplay = p.phone_type == Plugged::CARPLAY,
                wifi = ?p.wifi,
                "phone connected"
            ),
            Event::Message(Message::Unplugged) => {
                tracing::info!("phone disconnected");
                first_frame = true;
            }
            Event::Message(Message::CarPlay(c)) => {
                tracing::debug!(command = c.0, "command");
                mic.on_command(c.0);
            }
            Event::Message(m) => tracing::trace!(kind = ?m.msg_type(), "message"),
            Event::FrameError(e) => tracing::warn!(error = %e, "bad frame from the dongle"),
            Event::Disconnected(why) => {
                tracing::warn!(%why, after_s = opened.elapsed().as_secs(), "dongle went away");
                return;
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod touch {
    use super::*;
    use carlink_input::TouchPanel;

    /// Read the panel on its own thread and send each touch to the current session. If the
    /// panel can't be opened or goes away, keep retrying: video without touch beats nothing.
    pub fn start(cfg: &config::Touch, current: CurrentSender) -> Result<()> {
        let path = cfg.device().map(PathBuf::from);
        let (invert_x, invert_y) = (cfg.invert_x, cfg.invert_y);
        std::thread::Builder::new()
            .name("touch".into())
            .spawn(move || {
                loop {
                    match TouchPanel::open(path.as_deref(), invert_x, invert_y) {
                        Ok(panel) => {
                            tracing::info!(path = %panel.path.display(), name = %panel.name, range = ?panel.range, "touch panel grabbed");
                            forward(panel, &current);
                        }
                        Err(e) => tracing::warn!(error = %e, "no touch panel yet"),
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            })
            .context("starting the touch thread")?;
        Ok(())
    }

    fn forward(mut panel: TouchPanel, current: &CurrentSender) {
        loop {
            let touches = match panel.read() {
                Ok(t) => t,
                Err(e) => return tracing::warn!(error = %e, "touch panel read failed"),
            };
            let Ok(guard) = current.lock() else { return };
            let Some(sender) = guard.as_ref() else {
                continue;
            };
            for t in touches {
                tracing::debug!(?t, "touch");
                if let Err(e) = sender.send(Message::Touch(t)) {
                    tracing::debug!(error = %e, "touch not sent, session ending");
                    break;
                }
            }
        }
    }
}
