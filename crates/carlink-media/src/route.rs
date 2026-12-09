//! Turns AudioData into what the audio output should do. Pure, so it builds and tests without
//! GStreamer. docs/PROTOCOL.md "Audio streams" has the message shapes this follows.

use std::time::Duration;

use carlink_proto::{AudioData, AudioKind};

/// The two streams the dongle plays at once. Each gets its own volume, then they're mixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stream {
    /// Music, Siri and calls.
    Main,
    /// Turn prompts, mixed over Main.
    Nav,
}

impl Stream {
    pub const ALL: [Stream; 2] = [Stream::Main, Stream::Nav];

    pub fn name(self) -> &'static str {
        match self {
            Stream::Main => "main",
            Stream::Nav => "nav",
        }
    }
}

/// Interleaved S16LE at this rate and channel count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action<'a> {
    Pcm {
        stream: Stream,
        format: Format,
        data: &'a [u8],
    },
    /// Ramp the stream's volume to `level` (0.0 to 1.0) over `ramp`.
    Volume {
        stream: Stream,
        level: f64,
        ramp: Duration,
    },
    /// An `AudioCommand`. Only logged: the mixer copes with streams starting and stopping.
    Command { stream: Stream, command: u8 },
}

/// What to do with one AudioData, or `None` for a stream or format we don't know.
pub fn route(a: &AudioData) -> Option<Action<'_>> {
    let stream = match a.audio_type {
        AudioData::MAIN => Stream::Main,
        AudioData::NAV => Stream::Nav,
        _ => return None,
    };
    Some(match a.kind() {
        AudioKind::Pcm([]) => return None,
        AudioKind::Pcm(data) => {
            let (rate, channels) = AudioData::format(a.decode_type)?;
            Action::Pcm {
                stream,
                format: Format { rate, channels },
                data,
            }
        }
        AudioKind::Volume { level, ramp_s } => Action::Volume {
            stream,
            level: if level.is_finite() {
                f64::from(level.clamp(0.0, 1.0))
            } else {
                1.0
            },
            ramp: Duration::try_from_secs_f32(ramp_s)
                .unwrap_or(Duration::ZERO)
                .min(Duration::from_secs(5)),
        },
        AudioKind::Command(command) => Action::Command { stream, command },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use carlink_proto::{AudioCommand, AudioData};

    fn msg(decode_type: u32, audio_type: u32, volume: f32, rest: &[u8]) -> AudioData {
        AudioData {
            decode_type,
            volume,
            audio_type,
            rest: rest.to_vec(),
        }
    }

    #[test]
    fn music_goes_to_main_at_44100_stereo() {
        let a = msg(2, AudioData::MAIN, 0.0, &[0; 11520]);
        assert_eq!(
            route(&a),
            Some(Action::Pcm {
                stream: Stream::Main,
                format: Format {
                    rate: 44_100,
                    channels: 2
                },
                data: &[0; 11520],
            })
        );
    }

    #[test]
    fn siri_voice_is_main_at_16000_mono() {
        let a = msg(5, AudioData::MAIN, 0.0, &[0; 960]);
        assert!(matches!(
            route(&a),
            Some(Action::Pcm {
                stream: Stream::Main,
                format: Format {
                    rate: 16_000,
                    channels: 1
                },
                ..
            })
        ));
    }

    #[test]
    fn nav_prompts_go_to_the_nav_stream() {
        let a = msg(2, AudioData::NAV, 0.0, &[0; 11520]);
        assert!(matches!(
            route(&a),
            Some(Action::Pcm {
                stream: Stream::Nav,
                ..
            })
        ));
    }

    #[test]
    fn a_volume_ramp_becomes_a_volume_action() {
        let a = msg(2, AudioData::MAIN, 0.2, &0.5f32.to_le_bytes());
        assert_eq!(
            route(&a),
            Some(Action::Volume {
                stream: Stream::Main,
                level: f64::from(0.2f32),
                ramp: Duration::from_millis(500),
            })
        );
    }

    #[test]
    fn a_bad_volume_is_clamped_not_trusted() {
        let a = msg(2, AudioData::MAIN, 7.0, &f32::NAN.to_le_bytes());
        assert_eq!(
            route(&a),
            Some(Action::Volume {
                stream: Stream::Main,
                level: 1.0,
                ramp: Duration::ZERO,
            })
        );
    }

    #[test]
    fn commands_pass_through_for_logging() {
        let a = msg(2, AudioData::NAV, 0.0, &[AudioCommand::NAV_START]);
        assert_eq!(
            route(&a),
            Some(Action::Command {
                stream: Stream::Nav,
                command: AudioCommand::NAV_START
            })
        );
    }

    #[test]
    fn unknown_streams_and_formats_are_dropped() {
        assert_eq!(route(&msg(2, 9, 0.0, &[0; 64])), None);
        assert_eq!(route(&msg(99, AudioData::MAIN, 0.0, &[0; 64])), None);
        assert_eq!(route(&msg(2, AudioData::MAIN, 0.0, &[])), None, "empty PCM");
    }
}
