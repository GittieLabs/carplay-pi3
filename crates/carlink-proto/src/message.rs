//! One enum for any frame, in either direction.

use crate::messages::frame;
use crate::{
    AudioData, CarPlay, MessageType, Open, Plugged, SendFile, SoftwareVersion, Touch, VideoData,
};

/// A parsed frame. Types we model get their own variant. Everything else, including a known
/// type whose payload doesn't match its documented layout, is `Unknown` with the raw bytes,
/// so nothing the dongle says is ever dropped. `encode` gives back the exact bytes of any
/// frame `from_frame` was handed.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Open(Open),
    Plugged(Plugged),
    Unplugged,
    Touch(Touch),
    VideoData(VideoData),
    AudioData(AudioData),
    CarPlay(CarPlay),
    SendFile(SendFile),
    Heartbeat,
    SoftwareVersion(SoftwareVersion),
    Unknown { msg_type: u32, payload: Vec<u8> },
}

impl Message {
    /// Never fails: anything that doesn't parse becomes `Unknown`.
    pub fn from_frame(msg_type: u32, payload: Vec<u8>) -> Self {
        let t = MessageType::from(msg_type);
        if t == MessageType::VideoData {
            // By value, so a video frame's H.264 isn't copied.
            return match VideoData::from_vec(payload) {
                Ok(v) => Self::VideoData(v),
                Err(payload) => Self::Unknown { msg_type, payload },
            };
        }
        let parsed = match t {
            MessageType::Open => Open::parse(&payload).ok().map(Self::Open),
            MessageType::Plugged => Plugged::parse(&payload).ok().map(Self::Plugged),
            MessageType::Unplugged => payload.is_empty().then_some(Self::Unplugged),
            MessageType::Touch => Touch::parse(&payload).ok().map(Self::Touch),
            MessageType::AudioData => AudioData::parse(&payload).ok().map(Self::AudioData),
            MessageType::CarPlay => CarPlay::parse(&payload).ok().map(Self::CarPlay),
            MessageType::SendFile => SendFile::parse(&payload).ok().map(Self::SendFile),
            MessageType::Heartbeat => payload.is_empty().then_some(Self::Heartbeat),
            MessageType::SoftwareVersion => SoftwareVersion::parse(&payload)
                .ok()
                .map(Self::SoftwareVersion),
            _ => None,
        };
        parsed.unwrap_or(Self::Unknown { msg_type, payload })
    }

    pub fn msg_type(&self) -> MessageType {
        match self {
            Self::Open(_) => MessageType::Open,
            Self::Plugged(_) => MessageType::Plugged,
            Self::Unplugged => MessageType::Unplugged,
            Self::Touch(_) => MessageType::Touch,
            Self::VideoData(_) => MessageType::VideoData,
            Self::AudioData(_) => MessageType::AudioData,
            Self::CarPlay(_) => MessageType::CarPlay,
            Self::SendFile(_) => MessageType::SendFile,
            Self::Heartbeat => MessageType::Heartbeat,
            Self::SoftwareVersion(_) => MessageType::SoftwareVersion,
            Self::Unknown { msg_type, .. } => MessageType::from(*msg_type),
        }
    }

    pub fn payload(&self) -> Vec<u8> {
        match self {
            Self::Open(m) => m.payload(),
            Self::Plugged(m) => m.payload(),
            Self::Touch(m) => m.payload(),
            Self::VideoData(m) => m.payload(),
            Self::AudioData(m) => m.payload(),
            Self::CarPlay(m) => m.payload(),
            Self::SendFile(m) => m.payload(),
            Self::SoftwareVersion(m) => m.payload(),
            Self::Unplugged | Self::Heartbeat => Vec::new(),
            Self::Unknown { payload, .. } => payload.clone(),
        }
    }

    /// Header plus payload, ready to write to the dongle or a capture file.
    pub fn encode(&self) -> Vec<u8> {
        frame(self.msg_type(), &self.payload())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Header, MessageType, Open, SendFile};

    fn u32s(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// One payload per message type we model, as the dongle or a host would put it on the wire.
    fn samples() -> Vec<(u32, Vec<u8>)> {
        let mut video = u32s(&[1024, 600, 0, 1, 2]);
        video.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42]);
        let mut audio = u32s(&[4, 0x3f80_0000, 1]);
        audio.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let mut version = b"2025.02.25".to_vec();
        version.resize(32, 0);
        vec![
            (1, u32s(&[1024, 600, 30, 5, 49152, 2, 2])),
            (2, u32s(&[3])),
            (2, u32s(&[3, 1])),
            (4, vec![]),
            (5, u32s(&[14, 5000, 5000, 0])),
            (6, video),
            (7, audio),
            (8, u32s(&[23])),
            (153, SendFile::int("/tmp/screen_dpi", 160).payload()),
            (170, vec![]),
            (204, version),
            (3, u32s(&[7])),          // Phase/State: not modelled, kept raw
            (12, b"1234".to_vec()),   // BluetoothPIN: known code, kept raw
            (9999, vec![0xde, 0xad]), // code nobody has seen
        ]
    }

    #[test]
    fn every_sample_re_encodes_byte_for_byte() {
        for (code, payload) in samples() {
            let msg = Message::from_frame(code, payload.clone());
            let mut want = Header::new(MessageType::from(code), payload.len() as u32)
                .encode()
                .to_vec();
            want.extend_from_slice(&payload);
            assert_eq!(msg.encode(), want, "type {code} as {msg:?}");
            assert_eq!(u32::from(msg.msg_type()), code);
        }
    }

    #[test]
    fn known_types_parse_into_their_variants() {
        assert!(matches!(
            Message::from_frame(1, Open::for_panel(800, 480, 30).payload()),
            Message::Open(o) if o.width == 800
        ));
        assert!(matches!(Message::from_frame(4, vec![]), Message::Unplugged));
        assert!(matches!(
            Message::from_frame(170, vec![]),
            Message::Heartbeat
        ));
        let mut video = u32s(&[1024, 600, 0, 0, 0]);
        video.push(0x09);
        assert!(matches!(
            Message::from_frame(6, video),
            Message::VideoData(v) if v.h264 == [0x09]
        ));
    }

    #[test]
    fn unmodelled_and_unknown_types_keep_raw_bytes() {
        assert_eq!(
            Message::from_frame(9999, vec![1, 2, 3]),
            Message::Unknown {
                msg_type: 9999,
                payload: vec![1, 2, 3]
            }
        );
        assert!(matches!(
            Message::from_frame(12, b"1234".to_vec()),
            Message::Unknown { msg_type: 12, .. }
        ));
    }

    #[test]
    fn malformed_known_type_falls_back_to_raw() {
        // A VideoData too short for its sub header, and a Heartbeat with a body.
        assert_eq!(
            Message::from_frame(6, vec![0; 10]),
            Message::Unknown {
                msg_type: 6,
                payload: vec![0; 10]
            }
        );
        assert!(matches!(
            Message::from_frame(170, vec![1]),
            Message::Unknown { msg_type: 170, .. }
        ));
    }
}
