//! Mixes the dongle's audio streams into one steady 44.1 kHz stereo output.
//!
//! The dongle sends each stream in bursts (music in 65 ms chunks, Siri in 30 ms) with uneven
//! timing, and two streams can play at once (docs/PROTOCOL.md "Audio streams"). The HDMI
//! device takes only one opener, so mixing happens here: each stream is converted to the
//! output format and queued, a stream starts playing once it has `PREBUFFER` queued (which
//! absorbs the jitter), volume ramps follow the dongle's ducking, and `render` sums whatever
//! is playing. Whoever calls `render` (the output thread) sets the pace.

use std::collections::VecDeque;
use std::time::Duration;

pub use crate::route::{Format, Stream};

/// The mixer's output: interleaved S16LE stereo at this rate. 44.1 kHz is what music arrives
/// at, so music passes through untouched, and the panel's HDMI audio accepts it.
pub const OUTPUT_RATE: u32 = 44_100;
pub const OUTPUT_CHANNELS: usize = 2;
/// A stream starts playing once this much is queued: 80 ms, more than one 65 ms music chunk.
pub const PREBUFFER_FRAMES: usize = OUTPUT_RATE as usize * 80 / 1000;
/// At most this much is kept queued (500 ms). If the dongle sends faster than the output
/// plays, the oldest audio is dropped rather than letting latency grow.
pub const MAX_FRAMES: usize = OUTPUT_RATE as usize / 2;

type Frame = [f32; 2];

/// Linear interpolation from any rate and 1 or 2 channels to `OUTPUT_RATE` stereo. Keeps its
/// place across pushes, so chunk boundaries don't click.
#[derive(Debug, Default)]
struct Resampler {
    format: Option<Format>,
    prev: Option<Frame>,
    /// Position of the next output frame between `prev` (0.0) and the next input (1.0).
    t: f64,
}

impl Resampler {
    fn push(&mut self, format: Format, pcm: &[u8], out: &mut VecDeque<Frame>) {
        if self.format != Some(format) {
            *self = Self {
                format: Some(format),
                ..Self::default()
            };
        }
        let channels = usize::from(format.channels);
        let step = f64::from(format.rate) / f64::from(OUTPUT_RATE);
        for frame in pcm.chunks_exact(2 * channels) {
            let sample = |i: usize| {
                f32::from(i16::from_le_bytes([frame[2 * i], frame[2 * i + 1]])) / 32768.0
            };
            let cur = if channels == 1 {
                [sample(0); 2]
            } else {
                [sample(0), sample(1)]
            };
            if format.rate == OUTPUT_RATE {
                out.push_back(cur);
                continue;
            }
            let Some(prev) = self.prev else {
                // First input frame: it is the first output frame too.
                out.push_back(cur);
                self.prev = Some(cur);
                self.t = step;
                continue;
            };
            while self.t <= 1.0 {
                let t = self.t as f32;
                out.push_back([
                    prev[0] + (cur[0] - prev[0]) * t,
                    prev[1] + (cur[1] - prev[1]) * t,
                ]);
                self.t += step;
            }
            self.t -= 1.0;
            self.prev = Some(cur);
        }
    }
}

#[derive(Debug)]
struct Channel {
    queue: VecDeque<Frame>,
    resampler: Resampler,
    playing: bool,
    gain: f64,
    target: f64,
    /// Gain change per output frame while ramping.
    step: f64,
}

impl Channel {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            resampler: Resampler::default(),
            playing: false,
            gain: 1.0,
            target: 1.0,
            step: 0.0,
        }
    }

    fn next(&mut self) -> Frame {
        if self.gain != self.target {
            self.gain += self.step;
            if (self.step > 0.0 && self.gain >= self.target)
                || (self.step <= 0.0 && self.gain <= self.target)
            {
                self.gain = self.target;
            }
        }
        if !self.playing {
            if self.queue.len() < PREBUFFER_FRAMES {
                return [0.0; 2];
            }
            self.playing = true;
        }
        match self.queue.pop_front() {
            Some(f) => {
                let g = self.gain as f32;
                [f[0] * g, f[1] * g]
            }
            None => {
                self.playing = false;
                [0.0; 2]
            }
        }
    }
}

pub struct Mixer {
    main: Channel,
    nav: Channel,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            main: Channel::new(),
            nav: Channel::new(),
        }
    }

    fn channel(&mut self, stream: Stream) -> &mut Channel {
        match stream {
            Stream::Main => &mut self.main,
            Stream::Nav => &mut self.nav,
        }
    }

    /// Queue S16LE PCM for a stream. A torn trailing sample or a nonsense format is dropped.
    pub fn push(&mut self, stream: Stream, format: Format, pcm: &[u8]) {
        if format.rate == 0 || !(1..=2).contains(&format.channels) {
            return;
        }
        let ch = self.channel(stream);
        ch.resampler.push(format, pcm, &mut ch.queue);
        if ch.queue.len() > MAX_FRAMES {
            let excess = ch.queue.len() - MAX_FRAMES;
            ch.queue.drain(..excess);
        }
    }

    /// Ramp a stream's volume to `level` (0.0 to 1.0) over `ramp`, as the dongle asks.
    pub fn set_volume(&mut self, stream: Stream, level: f64, ramp: Duration) {
        let ch = self.channel(stream);
        ch.target = level.clamp(0.0, 1.0);
        let frames = (ramp.as_secs_f64() * f64::from(OUTPUT_RATE)).round();
        if frames < 1.0 {
            ch.gain = ch.target;
            ch.step = 0.0;
        } else {
            ch.step = (ch.target - ch.gain) / frames;
        }
    }

    /// How much audio is waiting on a stream.
    pub fn queued(&self, stream: Stream) -> Duration {
        let ch = match stream {
            Stream::Main => &self.main,
            Stream::Nav => &self.nav,
        };
        Duration::from_secs_f64(ch.queue.len() as f64 / f64::from(OUTPUT_RATE))
    }

    /// Fill `out` (interleaved stereo, so `out.len() / 2` frames) with the mix.
    pub fn render(&mut self, out: &mut [i16]) {
        for frame in out.chunks_exact_mut(OUTPUT_CHANNELS) {
            let a = self.main.next();
            let b = self.nav.next();
            for c in 0..OUTPUT_CHANNELS {
                let v = ((a[c] + b[c]) * 32768.0).round().clamp(-32768.0, 32767.0);
                frame[c] = v as i16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const STEREO_44K: Format = Format {
        rate: 44_100,
        channels: 2,
    };
    const MONO_16K: Format = Format {
        rate: 16_000,
        channels: 1,
    };

    /// S16LE bytes for interleaved samples.
    fn pcm(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    /// `frames` stereo frames of a constant value.
    fn steady(frames: usize, value: i16) -> Vec<u8> {
        pcm(&vec![value; frames * 2])
    }

    fn render(m: &mut Mixer, frames: usize) -> Vec<i16> {
        let mut out = vec![0i16; frames * 2];
        m.render(&mut out);
        out
    }

    #[test]
    fn nothing_queued_renders_silence() {
        let mut m = Mixer::new();
        assert!(render(&mut m, 441).iter().all(|&s| s == 0));
    }

    #[test]
    fn a_stream_waits_for_the_prebuffer_before_playing() {
        let mut m = Mixer::new();
        m.push(
            Stream::Main,
            STEREO_44K,
            &steady(PREBUFFER_FRAMES - 1, 1000),
        );
        assert!(
            render(&mut m, 100).iter().all(|&s| s == 0),
            "not enough yet"
        );
        m.push(Stream::Main, STEREO_44K, &steady(1, 1000));
        assert!(
            render(&mut m, 100).iter().all(|&s| s == 1000),
            "now it plays"
        );
    }

    #[test]
    fn matching_format_passes_through_sample_for_sample() {
        let mut m = Mixer::new();
        let samples: Vec<i16> = (0..PREBUFFER_FRAMES as i16 * 2).collect();
        m.push(Stream::Main, STEREO_44K, &pcm(&samples));
        assert_eq!(render(&mut m, PREBUFFER_FRAMES), samples);
    }

    #[test]
    fn two_streams_are_summed_and_clipped() {
        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &steady(PREBUFFER_FRAMES, 1000));
        m.push(Stream::Nav, STEREO_44K, &steady(PREBUFFER_FRAMES, 2000));
        assert!(render(&mut m, 10).iter().all(|&s| s == 3000));

        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &steady(PREBUFFER_FRAMES, 30_000));
        m.push(Stream::Nav, STEREO_44K, &steady(PREBUFFER_FRAMES, 30_000));
        assert!(render(&mut m, 10).iter().all(|&s| s == i16::MAX));
    }

    #[test]
    fn mono_16k_is_resampled_to_stereo_44k() {
        let mut m = Mixer::new();
        // 250 ms of 16 kHz mono becomes about 250 ms of 44.1 kHz stereo.
        m.push(Stream::Main, MONO_16K, &pcm(&vec![500; 4_000]));
        let queued = m.queued(Stream::Main);
        assert!(
            (queued.as_secs_f64() - 0.25).abs() < 0.001,
            "queued {queued:?}"
        );
        let out = render(&mut m, 1000);
        assert!(out.iter().all(|&s| s == 500), "constant stays constant");
    }

    #[test]
    fn resampling_interpolates_between_samples() {
        let mut m = Mixer::new();
        // A ramp at 22050 Hz mono doubles to 44100: every other output frame is a midpoint.
        let ramp: Vec<i16> = (0..PREBUFFER_FRAMES as i16).map(|i| i * 8).collect();
        m.push(
            Stream::Main,
            Format {
                rate: 22_050,
                channels: 1,
            },
            &pcm(&ramp),
        );
        let out = render(&mut m, 5);
        let left: Vec<i16> = out.iter().step_by(2).copied().collect();
        assert_eq!(left, [0, 4, 8, 12, 16]);
    }

    #[test]
    fn a_volume_ramp_is_linear_and_lands_on_the_target() {
        let mut m = Mixer::new();
        m.push(
            Stream::Main,
            STEREO_44K,
            &steady(OUTPUT_RATE as usize, 10_000),
        );
        // Duck to 0.2 over 100 ms (4410 frames), as the dongle does for nav prompts (0.5 s).
        m.set_volume(Stream::Main, 0.2, Duration::from_millis(100));
        let out = render(&mut m, 4410 + 100);
        let mid = out[2205 * 2];
        assert!((5900..=6100).contains(&mid), "halfway down: {mid}");
        assert!(out[4410 * 2..].iter().all(|&s| s == 2000), "settled at 0.2");
    }

    #[test]
    fn a_zero_ramp_is_immediate() {
        let mut m = Mixer::new();
        m.push(Stream::Nav, STEREO_44K, &steady(PREBUFFER_FRAMES, 10_000));
        m.set_volume(Stream::Nav, 0.5, Duration::ZERO);
        assert!(render(&mut m, 10).iter().all(|&s| s == 5000));
    }

    #[test]
    fn running_dry_goes_silent_then_prebuffers_again() {
        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &steady(PREBUFFER_FRAMES, 1000));
        render(&mut m, PREBUFFER_FRAMES);
        assert!(render(&mut m, 10).iter().all(|&s| s == 0), "dry");
        m.push(Stream::Main, STEREO_44K, &steady(10, 1000));
        assert!(
            render(&mut m, 10).iter().all(|&s| s == 0),
            "a trickle doesn't restart it"
        );
    }

    #[test]
    fn the_queue_is_capped_so_latency_cant_grow() {
        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &steady(MAX_FRAMES * 3, 1000));
        assert_eq!(
            m.queued(Stream::Main),
            Duration::from_secs_f64(MAX_FRAMES as f64 / OUTPUT_RATE as f64)
        );
    }

    #[test]
    fn a_format_change_mid_stream_is_handled() {
        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &steady(PREBUFFER_FRAMES, 1000));
        m.push(Stream::Main, MONO_16K, &pcm(&vec![1000; 1600]));
        let out = render(&mut m, PREBUFFER_FRAMES + 4000);
        assert!(out.iter().all(|&s| s == 1000), "music then Siri, no glitch");
    }

    #[test]
    fn a_torn_sample_is_ignored_not_a_panic() {
        let mut m = Mixer::new();
        m.push(Stream::Main, STEREO_44K, &[1, 2, 3]);
        m.push(
            Stream::Main,
            Format {
                rate: 0,
                channels: 2,
            },
            &steady(10, 1),
        );
        assert_eq!(m.queued(Stream::Main), Duration::ZERO);
    }
}
