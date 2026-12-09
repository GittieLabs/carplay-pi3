//! The microphone for Siri and calls. The dongle sends CarPlay command 1 when the phone opens
//! the mic and 2 when it closes it (docs/PROTOCOL.md); in between, mic audio goes to the
//! dongle as AudioData (16 kHz mono). The capture thread keeps the mic open all the time so
//! there's no start-up gap, and only sends while the dongle is asking.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use carlink_proto::CarPlay;

use crate::CurrentSender;
use crate::config::MicDevice;

pub struct Mic {
    /// The dongle has asked for mic audio (command 1) and not yet said stop (command 2).
    recording: Arc<AtomicBool>,
    /// A mic is open right now.
    present: Arc<AtomicBool>,
}

impl Mic {
    pub fn start(device: Option<MicDevice>, current: CurrentSender) -> Self {
        let recording = Arc::new(AtomicBool::new(false));
        let present = Arc::new(AtomicBool::new(false));
        match device {
            Some(d) => capture::spawn(d, current, recording.clone(), present.clone()),
            None => tracing::info!("mic is off in the config: Siri and calls won't hear you"),
        }
        Self { recording, present }
    }

    /// Act on a CarPlay command from the dongle. Only 1 and 2 matter here.
    pub fn on_command(&self, command: u32) {
        match command {
            CarPlay::START_RECORD => {
                self.recording.store(true, Ordering::Release);
                if self.present.load(Ordering::Acquire) {
                    tracing::info!("phone opened the mic, sending mic audio");
                } else {
                    tracing::warn!("phone opened the mic, but there's no mic to send");
                }
            }
            CarPlay::STOP_RECORD => {
                self.recording.store(false, Ordering::Release);
                tracing::info!("phone closed the mic");
            }
            _ => {}
        }
    }

    /// The dongle went away: never carry "recording" into the next session.
    pub fn session_ended(&self) {
        self.recording.store(false, Ordering::Release);
    }
}

#[cfg(feature = "pi")]
mod capture {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use carlink_media::capture::detect_capture_device;
    use carlink_media::mic::MicSource;
    use carlink_proto::{AudioData, Message};

    use crate::CurrentSender;
    use crate::config::MicDevice;

    const PULL_TIMEOUT: Duration = Duration::from_millis(100);
    const RETRY: Duration = Duration::from_secs(5);

    pub fn spawn(
        device: MicDevice,
        current: CurrentSender,
        recording: Arc<AtomicBool>,
        present: Arc<AtomicBool>,
    ) {
        let started = std::thread::Builder::new()
            .name("mic".into())
            .spawn(move || {
                let mut said_missing = false;
                loop {
                    let name = match &device {
                        MicDevice::Named(n) => Some(n.clone()),
                        MicDevice::Auto => detect_capture_device(),
                    };
                    let Some(name) = name else {
                        if !said_missing {
                            tracing::warn!(
                                "no mic found; Siri and calls won't hear you until one is plugged in"
                            );
                            said_missing = true;
                        }
                        std::thread::sleep(RETRY);
                        continue;
                    };
                    let source = match MicSource::start(&name) {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::warn!(device = %name, error = %e, "mic failed to start");
                            std::thread::sleep(RETRY);
                            continue;
                        }
                    };
                    tracing::info!(device = %name, "mic open");
                    said_missing = false;
                    present.store(true, Ordering::Release);
                    if let Err(e) = run(&source, &current, &recording) {
                        tracing::warn!(device = %name, error = %e, "mic stopped, reopening");
                    }
                    present.store(false, Ordering::Release);
                    drop(source);
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        if let Err(e) = started {
            tracing::error!(error = %e, "couldn't start the mic thread; no mic");
        }
    }

    /// Pull mic audio until the pipeline fails. Sends only while `recording`.
    fn run(
        source: &MicSource,
        current: &CurrentSender,
        recording: &AtomicBool,
    ) -> anyhow::Result<()> {
        let mut last_check = Instant::now();
        let mut sent_bytes = 0u64;
        let mut was_recording = false;
        loop {
            if last_check.elapsed() >= Duration::from_secs(1) {
                source.check()?;
                last_check = Instant::now();
            }
            let Some(chunk) = source.pull(PULL_TIMEOUT)? else {
                continue;
            };
            let now_recording = recording.load(Ordering::Acquire);
            if was_recording && !now_recording {
                tracing::info!(
                    seconds = sent_bytes as f64 / 32_000.0,
                    "mic audio sent this time"
                );
                sent_bytes = 0;
            }
            was_recording = now_recording;
            if !now_recording {
                continue;
            }
            let guard = current.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(sender) = guard.as_ref()
                && sender
                    .send(Message::AudioData(AudioData::mic(&chunk)))
                    .is_ok()
            {
                sent_bytes += chunk.len() as u64;
            }
        }
    }
}

#[cfg(not(feature = "pi"))]
mod capture {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::CurrentSender;
    use crate::config::MicDevice;

    pub fn spawn(
        device: MicDevice,
        _current: CurrentSender,
        _recording: Arc<AtomicBool>,
        _present: Arc<AtomicBool>,
    ) {
        tracing::warn!(?device, "built without the pi feature: no mic capture");
    }
}
