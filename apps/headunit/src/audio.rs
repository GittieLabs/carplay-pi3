//! Sound from the dongle: each AudioData goes through carlink-media's router into the mixer,
//! and an output thread plays the mix (docs/PROTOCOL.md "Audio streams"). Without the `pi`
//! feature there's no output thread; messages are still routed so the logs show the streams.

use std::sync::{Arc, Mutex, MutexGuard};

use carlink_media::mix::Mixer;
use carlink_media::route::{Action, Format, Stream, route};
use carlink_proto::{AudioCommand, AudioData};

pub struct Audio {
    mixer: Arc<Mutex<Mixer>>,
    /// Last PCM format seen per stream (main, nav), to log when it changes: music is 44.1 kHz
    /// stereo, Siri 16 kHz mono, and calls may differ again.
    formats: Mutex<[Option<Format>; 2]>,
}

impl Audio {
    /// Start the output on `device` (an ALSA name), or run silent if it's `None`.
    pub fn start(device: Option<String>) -> Self {
        let mixer = Arc::new(Mutex::new(Mixer::new()));
        match device {
            Some(d) => output::spawn(d, mixer.clone()),
            None => tracing::info!("audio output is off in the config"),
        }
        Self {
            mixer,
            formats: Mutex::new([None; 2]),
        }
    }

    pub fn handle(&self, a: &AudioData) {
        let Some(action) = route(a) else {
            tracing::debug!(
                a.decode_type,
                a.audio_type,
                len = a.rest.len(),
                "audio we don't handle"
            );
            return;
        };
        match action {
            Action::Pcm {
                stream,
                format,
                data,
            } => {
                self.note_format(stream, format);
                lock(&self.mixer).push(stream, format, data);
            }
            Action::Volume {
                stream,
                level,
                ramp,
            } => {
                tracing::debug!(stream = stream.name(), level, ?ramp, "audio volume");
                lock(&self.mixer).set_volume(stream, level, ramp);
            }
            Action::Command { stream, command } => {
                tracing::info!(
                    stream = stream.name(),
                    command,
                    name = command_name(command),
                    "audio"
                )
            }
        }
    }
}

impl Audio {
    fn note_format(&self, stream: Stream, format: Format) {
        let mut formats = self
            .formats
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = &mut formats[stream as usize];
        if *slot != Some(format) {
            tracing::info!(
                stream = stream.name(),
                rate = format.rate,
                channels = format.channels,
                "audio format"
            );
            *slot = Some(format);
        }
    }
}

/// A poisoned lock only means another thread panicked mid-mix; the queues are still usable.
fn lock(m: &Mutex<Mixer>) -> MutexGuard<'_, Mixer> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn command_name(c: u8) -> &'static str {
    match c {
        AudioCommand::OUTPUT_START => "output start",
        AudioCommand::OUTPUT_STOP => "output stop",
        AudioCommand::INPUT_CONFIG => "input config",
        AudioCommand::CALL_START => "call start",
        AudioCommand::CALL_STOP => "call stop",
        AudioCommand::NAV_START => "nav start",
        AudioCommand::NAV_STOP => "nav stop",
        AudioCommand::SIRI_START => "Siri start",
        AudioCommand::SIRI_STOP => "Siri stop",
        AudioCommand::MEDIA_START => "media start",
        AudioCommand::MEDIA_STOP => "media stop",
        AudioCommand::ALERT_START => "alert start",
        AudioCommand::ALERT_STOP => "alert stop",
        _ => "?",
    }
}

#[cfg(feature = "pi")]
mod output {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use carlink_media::audio::AudioSink;
    use carlink_media::mix::{Mixer, OUTPUT_CHANNELS, OUTPUT_RATE};

    /// 10 ms of output per push.
    const CHUNK_FRAMES: usize = OUTPUT_RATE as usize / 100;

    /// Render the mix and push it to ALSA forever. The push blocks while the sound card is
    /// full, so this runs at the card's pace. If the device fails, wait and reopen it.
    pub fn spawn(device: String, mixer: Arc<Mutex<Mixer>>) {
        let started = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let mut buf = vec![0i16; CHUNK_FRAMES * OUTPUT_CHANNELS];
                loop {
                    let mut sink = match AudioSink::start(&device) {
                        Ok(s) => {
                            tracing::info!(%device, "audio output started");
                            s
                        }
                        Err(e) => {
                            tracing::error!(%device, error = %e, "audio output failed to start");
                            std::thread::sleep(Duration::from_secs(2));
                            continue;
                        }
                    };
                    for n in 0u64.. {
                        super::lock(&mixer).render(&mut buf);
                        let result = sink
                            .push(&buf)
                            .and_then(|()| if n % 50 == 0 { sink.check() } else { Ok(()) });
                        if let Err(e) = result {
                            tracing::error!(error = %e, "audio output error, restarting it");
                            break;
                        }
                    }
                    drop(sink);
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
        if let Err(e) = started {
            tracing::error!(error = %e, "couldn't start the audio thread; no sound");
        }
    }
}

#[cfg(not(feature = "pi"))]
mod output {
    use std::sync::{Arc, Mutex};

    use carlink_media::mix::Mixer;

    pub fn spawn(device: String, _mixer: Arc<Mutex<Mixer>>) {
        tracing::warn!(%device, "built without the pi feature: audio is routed, not played");
    }
}
