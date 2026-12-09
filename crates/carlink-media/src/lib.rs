//! Media pipelines. The pick (docs/STACK_DECISION.md) is GStreamer driving the Pi 3's
//! VideoCore IV decoder through V4L2 and showing frames on a KMS plane, with no desktop.

pub mod capture;
pub mod mix;
pub mod route;

/// The video pipeline we build in M2. Prove it by hand on the Pi first (SPEC.md, M0):
/// `gst-launch-1.0 filesrc location=test.h264 ! h264parse ! v4l2h264dec ! kmssink`
pub const VIDEO_PIPELINE: &str = "appsrc name=src is-live=true format=time do-timestamp=true \
     caps=video/x-h264,stream-format=byte-stream,alignment=au \
     ! h264parse ! v4l2h264dec ! kmssink sync=false";

/// The audio output: the mixer's steady 44.1 kHz stereo (`mix::Mixer`) into ALSA. One
/// pipeline for everything, because the Pi's HDMI audio device takes only one opener. appsrc
/// blocks once ~40 ms is queued, so the thread pushing into it is paced by the sound card.
pub const AUDIO_PIPELINE: &str = "appsrc name=src format=time block=true max-bytes=7056 \
     caps=audio/x-raw,format=S16LE,rate=44100,channels=2,layout=interleaved \
     ! audioconvert ! audioresample \
     ! alsasink name=sink buffer-time=100000 latency-time=10000";

/// Microphone capture: whatever the mic gives, as 16 kHz mono S16LE (what the dongle wants for
/// mic audio, docs/PROTOCOL.md) into an appsink. `alsasrc`'s device is set in code. The appsink
/// keeps at most 10 buffers and drops the oldest, so a stalled reader never builds up delay.
pub const MIC_PIPELINE: &str = "alsasrc name=mic buffer-time=100000 latency-time=20000 \
     ! audioconvert ! audioresample \
     ! audio/x-raw,format=S16LE,rate=16000,channels=1,layout=interleaved \
     ! appsink name=sink sync=false max-buffers=10 drop=true";

#[cfg(feature = "gst")]
mod pipe {
    use anyhow::{Context, Result};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app::AppSrc;

    pub fn parse(description: &str) -> Result<gst::Pipeline> {
        gst::init()?;
        gst::parse::launch(description)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| anyhow::anyhow!("not a pipeline"))
    }

    pub fn launch(description: &str) -> Result<(gst::Pipeline, AppSrc)> {
        let pipeline = parse(description)?;
        let src = pipeline
            .by_name("src")
            .context("appsrc missing")?
            .downcast::<AppSrc>()
            .map_err(|_| anyhow::anyhow!("src is not an appsrc"))?;
        Ok((pipeline, src))
    }

    /// Drain a pipeline's bus without blocking. Warnings are logged; an error or end of
    /// stream comes back as `Err`, and the caller should drop the pipeline and start anew.
    pub fn check(pipeline: &gst::Pipeline, what: &str) -> Result<()> {
        let Some(bus) = pipeline.bus() else {
            return Ok(());
        };
        while let Some(msg) = bus.pop() {
            match msg.view() {
                gst::MessageView::Error(e) => {
                    anyhow::bail!(
                        "{what}: {} from {}: {}",
                        e.error(),
                        source(&msg),
                        e.debug().unwrap_or_default()
                    );
                }
                gst::MessageView::Warning(w) => tracing::warn!(
                    from = %source(&msg),
                    debug = %w.debug().unwrap_or_default(),
                    "gstreamer {what}: {}",
                    w.error()
                ),
                gst::MessageView::Eos(_) => anyhow::bail!("{what} pipeline ended (EOS)"),
                _ => {}
            }
        }
        Ok(())
    }

    fn source(msg: &gst::Message) -> String {
        msg.src()
            .map(|s| s.path_string().to_string())
            .unwrap_or_else(|| "?".into())
    }
}

#[cfg(feature = "gst")]
pub mod video {
    use anyhow::Result;
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app::AppSrc;

    /// Owns the running video pipeline. Feed it raw H.264 from VideoData payloads.
    pub struct VideoSink {
        pipeline: gst::Pipeline,
        src: AppSrc,
    }

    impl VideoSink {
        pub fn start() -> Result<Self> {
            let (pipeline, src) = super::pipe::launch(super::VIDEO_PIPELINE)?;
            pipeline.set_state(gst::State::Playing)?;
            Ok(Self { pipeline, src })
        }

        pub fn push(&self, h264: &[u8]) -> Result<()> {
            let buf = gst::Buffer::from_slice(h264.to_vec());
            self.src
                .push_buffer(buf)
                .map_err(|e| anyhow::anyhow!("push: {e:?}"))?;
            Ok(())
        }

        /// See `pipe::check`.
        pub fn check(&self) -> Result<()> {
            super::pipe::check(&self.pipeline, "video")
        }
    }

    impl Drop for VideoSink {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(feature = "gst")]
pub mod audio {
    use anyhow::{Context, Result};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app::AppSrc;

    use crate::mix::{OUTPUT_CHANNELS, OUTPUT_RATE};

    /// Owns the running audio pipeline. Push the mixer's output; `push` blocks when the
    /// sound card is full, which paces the caller.
    pub struct AudioSink {
        pipeline: gst::Pipeline,
        src: AppSrc,
        /// Frames pushed so far, for timestamps.
        frames: u64,
    }

    impl AudioSink {
        /// `device` is an ALSA name, e.g. "default:CARD=vc4hdmi" for the panel's jack.
        pub fn start(device: &str) -> Result<Self> {
            let (pipeline, src) = super::pipe::launch(super::AUDIO_PIPELINE)?;
            pipeline
                .by_name("sink")
                .context("alsasink missing")?
                .set_property("device", device);
            pipeline.set_state(gst::State::Playing)?;
            Ok(Self {
                pipeline,
                src,
                frames: 0,
            })
        }

        /// Interleaved S16 stereo at `OUTPUT_RATE`.
        pub fn push(&mut self, samples: &[i16]) -> Result<()> {
            let frames = (samples.len() / OUTPUT_CHANNELS) as u64;
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            let mut buf = gst::Buffer::from_mut_slice(bytes);
            let rate = u64::from(OUTPUT_RATE);
            {
                let b = buf.get_mut().context("fresh buffer")?;
                b.set_pts(gst::ClockTime::from_nseconds(
                    self.frames * 1_000_000_000 / rate,
                ));
                b.set_duration(gst::ClockTime::from_nseconds(frames * 1_000_000_000 / rate));
            }
            self.frames += frames;
            self.src
                .push_buffer(buf)
                .map_err(|e| anyhow::anyhow!("push: {e:?}"))?;
            Ok(())
        }

        /// See `pipe::check`.
        pub fn check(&self) -> Result<()> {
            super::pipe::check(&self.pipeline, "audio")
        }
    }

    impl Drop for AudioSink {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(feature = "gst")]
pub mod mic {
    use std::time::Duration;

    use anyhow::{Context, Result};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app::AppSink;

    /// Owns the running mic pipeline. Pull 16 kHz mono S16LE chunks from it.
    pub struct MicSource {
        pipeline: gst::Pipeline,
        sink: AppSink,
    }

    impl MicSource {
        /// `device` is an ALSA capture name, e.g. "plughw:CARD=Device,DEV=0".
        pub fn start(device: &str) -> Result<Self> {
            let pipeline = super::pipe::parse(super::MIC_PIPELINE)?;
            pipeline
                .by_name("mic")
                .context("alsasrc missing")?
                .set_property("device", device);
            let sink = pipeline
                .by_name("sink")
                .context("appsink missing")?
                .downcast::<AppSink>()
                .map_err(|_| anyhow::anyhow!("sink is not an appsink"))?;
            pipeline.set_state(gst::State::Playing)?;
            Ok(Self { pipeline, sink })
        }

        /// The next chunk of samples, or `None` if none arrived within `timeout`.
        pub fn pull(&self, timeout: Duration) -> Result<Option<Vec<u8>>> {
            let Some(sample) = self
                .sink
                .try_pull_sample(gst::ClockTime::from_nseconds(timeout.as_nanos() as u64))
            else {
                if self.sink.is_eos() {
                    anyhow::bail!("mic pipeline ended (EOS)");
                }
                return Ok(None);
            };
            let buffer = sample.buffer().context("sample without a buffer")?;
            let map = buffer.map_readable().context("mapping mic buffer")?;
            Ok(Some(map.as_slice().to_vec()))
        }

        /// See `pipe::check`.
        pub fn check(&self) -> Result<()> {
            super::pipe::check(&self.pipeline, "mic")
        }
    }

    impl Drop for MicSource {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}
