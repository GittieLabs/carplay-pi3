//! The video output. With the `pi` feature it's the GStreamer pipeline in carlink-media
//! (appsrc ! h264parse ! v4l2h264dec ! kmssink). Without it, so headunit still builds and
//! runs on a Mac, frames are only counted.

#[cfg(not(feature = "pi"))]
use anyhow::Result;

#[cfg(feature = "pi")]
pub use carlink_media::video::VideoSink as Sink;

#[cfg(not(feature = "pi"))]
pub struct Sink;

#[cfg(not(feature = "pi"))]
impl Sink {
    pub fn start() -> Result<Self> {
        tracing::warn!("built without the pi feature: video is counted, not shown");
        Ok(Self)
    }

    pub fn push(&self, _h264: &[u8]) -> Result<()> {
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        Ok(())
    }
}

/// Owns the sink and replaces it if GStreamer reports an error, so one bad frame or a
/// decoder hiccup doesn't leave the screen dead until the service restarts.
pub struct Video {
    sink: Option<Sink>,
}

impl Video {
    pub fn start() -> Self {
        let mut v = Self { sink: None };
        v.ensure();
        v
    }

    fn ensure(&mut self) {
        if self.sink.is_none() {
            match Sink::start() {
                Ok(s) => {
                    tracing::info!("video pipeline started");
                    self.sink = Some(s);
                }
                Err(e) => tracing::error!(error = %e, "video pipeline failed to start"),
            }
        }
    }

    pub fn push(&mut self, h264: &[u8]) {
        self.ensure();
        if let Some(s) = &self.sink
            && let Err(e) = s.push(h264)
        {
            tracing::warn!(error = %e, "pushing video failed, restarting the pipeline");
            self.sink = None;
        }
    }

    /// Call often: picks up GStreamer errors and restarts the pipeline on the next frame.
    pub fn check(&mut self) {
        if let Some(s) = &self.sink
            && let Err(e) = s.check()
        {
            tracing::error!(error = %e, "video pipeline error, restarting it");
            self.sink = None;
        }
    }
}

/// How often to ask the dongle for a key frame (node-carplay's CarPlay frameInterval).
pub const KEY_FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// When to send `CarPlay::FRAME`. node-carplay starts asking on Plugged, but a phone whose
/// session outlived a headunit restart sends no Plugged and no key frame, so the decoder never
/// draws. So ask from the moment the session opens, then every interval.
pub struct KeyFrameRequests {
    next: std::time::Instant,
    every: std::time::Duration,
}

impl KeyFrameRequests {
    pub fn new(now: std::time::Instant, every: std::time::Duration) -> Self {
        Self { next: now, every }
    }

    /// True when a request should go out now; schedules the next one.
    pub fn due(&mut self, now: std::time::Instant) -> bool {
        if now < self.next {
            return false;
        }
        self.next = now + self.every;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn key_frame_request_due_at_open_then_every_interval() {
        let t0 = Instant::now();
        let mut k = KeyFrameRequests::new(t0, Duration::from_secs(5));
        assert!(k.due(t0), "ask as soon as the session opens");
        assert!(!k.due(t0 + Duration::from_millis(200)));
        assert!(!k.due(t0 + Duration::from_millis(4900)));
        assert!(k.due(t0 + Duration::from_secs(5)));
        assert!(!k.due(t0 + Duration::from_secs(6)));
        assert!(k.due(t0 + Duration::from_secs(10)));
    }

    #[test]
    fn key_frame_request_after_a_long_gap_fires_once() {
        let t0 = Instant::now();
        let mut k = KeyFrameRequests::new(t0, Duration::from_secs(5));
        assert!(k.due(t0));
        assert!(k.due(t0 + Duration::from_secs(30)));
        assert!(!k.due(t0 + Duration::from_secs(31)));
    }
}
