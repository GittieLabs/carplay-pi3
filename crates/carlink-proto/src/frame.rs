//! Turns the byte stream from the bulk IN endpoint into frames. USB reads don't line up with
//! messages: one read can hold half a header or several messages, so bytes are buffered here
//! until a whole frame is in.

use crate::{HEADER_LEN, Header, MAGIC, ProtoError};

/// A header and its payload, not yet interpreted. `Message::from_frame` does that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub header: Header,
    pub payload: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct FrameParser {
    buf: Vec<u8>,
    max_payload: usize,
}

impl FrameParser {
    /// FastCarPlay treats anything over 2 MiB as a corrupt header. A sanity limit, not a
    /// protocol rule; it stops one bad length from making us wait forever.
    pub const DEFAULT_MAX_PAYLOAD: usize = 2 * 1024 * 1024;

    pub fn new() -> Self {
        Self::with_max_payload(Self::DEFAULT_MAX_PAYLOAD)
    }

    pub fn with_max_payload(max_payload: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_payload,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Bytes held back waiting for the rest of a frame.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// The next whole frame, `None` if more bytes are needed, or an error for a bad header.
    /// After an error the parser skips ahead to the next 0x55aa55aa, so calling again
    /// carries on with the stream.
    pub fn next_frame(&mut self) -> Option<Result<Frame, ProtoError>> {
        if self.buf.len() < HEADER_LEN {
            return None;
        }
        let header = match Header::decode(&self.buf) {
            Ok(h) => h,
            Err(e) => {
                self.resync();
                return Some(Err(e));
            }
        };
        let len = header.payload_len as usize;
        if len > self.max_payload {
            self.resync();
            return Some(Err(ProtoError::TooLong {
                len,
                max: self.max_payload,
            }));
        }
        let end = HEADER_LEN + len;
        if self.buf.len() < end {
            return None;
        }
        let payload = self.buf[HEADER_LEN..end].to_vec();
        self.buf.drain(..end);
        Some(Ok(Frame { header, payload }))
    }

    /// Drop the bad header's first byte and everything up to the next magic. If there is no
    /// magic yet, keep any tail that could be the start of one split across reads.
    fn resync(&mut self) {
        let magic = MAGIC.to_le_bytes();
        let next = self.buf[1..]
            .windows(magic.len())
            .position(|w| w == magic)
            .map(|i| i + 1);
        let keep_from = next.unwrap_or_else(|| {
            let tail = (1..magic.len())
                .rev()
                .find(|&k| self.buf.ends_with(&magic[..k]))
                .unwrap_or(0);
            self.buf.len() - tail
        });
        self.buf.drain(..keep_from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Header, MAGIC_ENCRYPTED, MessageType, ProtoError};

    fn frame(code: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Header::new(MessageType::from(code), payload.len() as u32)
            .encode()
            .to_vec();
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn waits_for_a_whole_frame() {
        let bytes = frame(8, &23u32.to_le_bytes());
        let mut p = FrameParser::new();
        p.push(&bytes[..10]);
        assert!(p.next_frame().is_none());
        p.push(&bytes[10..18]);
        assert!(p.next_frame().is_none());
        p.push(&bytes[18..]);
        let f = p.next_frame().unwrap().unwrap();
        assert_eq!(f.header.msg_type, MessageType::CarPlay);
        assert_eq!(f.payload, 23u32.to_le_bytes());
        assert!(p.next_frame().is_none());
        assert_eq!(p.buffered(), 0);
    }

    #[test]
    fn yields_two_frames_from_one_push() {
        let mut bytes = frame(170, &[]);
        bytes.extend(frame(4, &[]));
        let mut p = FrameParser::new();
        p.push(&bytes);
        assert_eq!(
            p.next_frame().unwrap().unwrap().header.msg_type,
            MessageType::Heartbeat
        );
        assert_eq!(
            p.next_frame().unwrap().unwrap().header.msg_type,
            MessageType::Unplugged
        );
        assert!(p.next_frame().is_none());
    }

    #[test]
    fn garbage_is_reported_once_then_skipped_to_the_next_magic() {
        let mut bytes = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17];
        bytes.extend(frame(4, &[]));
        let mut p = FrameParser::new();
        p.push(&bytes);
        assert!(matches!(p.next_frame(), Some(Err(ProtoError::BadMagic(_)))));
        assert_eq!(
            p.next_frame().unwrap().unwrap().header.msg_type,
            MessageType::Unplugged
        );
        assert!(p.next_frame().is_none());
    }

    #[test]
    fn keeps_a_magic_split_across_pushes_while_resyncing() {
        let good = frame(4, &[]);
        let mut p = FrameParser::new();
        let mut first = vec![0xee; 20];
        first.extend_from_slice(&good[..2]);
        p.push(&first);
        assert!(matches!(p.next_frame(), Some(Err(ProtoError::BadMagic(_)))));
        assert!(p.next_frame().is_none());
        p.push(&good[2..]);
        assert_eq!(
            p.next_frame().unwrap().unwrap().header.msg_type,
            MessageType::Unplugged
        );
    }

    #[test]
    fn encrypted_framing_is_an_error() {
        let mut bytes = frame(4, &[]);
        bytes[0..4].copy_from_slice(&MAGIC_ENCRYPTED.to_le_bytes());
        let mut p = FrameParser::new();
        p.push(&bytes);
        assert_eq!(p.next_frame(), Some(Err(ProtoError::Encrypted)));
    }

    #[test]
    fn refuses_a_payload_over_the_limit() {
        let mut p = FrameParser::with_max_payload(8);
        p.push(&frame(6, &[0; 9]));
        assert_eq!(
            p.next_frame(),
            Some(Err(ProtoError::TooLong { len: 9, max: 8 }))
        );
    }
}
