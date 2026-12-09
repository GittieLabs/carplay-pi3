//! Payload layouts. All little endian. Each struct cites its source; docs/PROTOCOL.md has the
//! tables. Every struct has `parse` (payload bytes to struct) and `payload` (struct to payload
//! bytes), and `parse` followed by `payload` gives back the same bytes, so captures replay
//! exactly.

use crate::{Header, MessageType, ProtoError, read_u32};

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn exact_len(payload: &[u8], len: usize) -> Result<(), ProtoError> {
    if payload.len() == len {
        Ok(())
    } else {
        Err(ProtoError::Length {
            expected: len,
            got: payload.len(),
        })
    }
}

/// Header plus payload, ready to write.
pub(crate) fn frame(msg_type: MessageType, payload: &[u8]) -> Vec<u8> {
    let mut out = Header::new(msg_type, payload.len() as u32)
        .encode()
        .to_vec();
    out.extend_from_slice(payload);
    out
}

/// Host to dongle, and echoed back by the dongle when it accepts. Seven u32s: width, height,
/// fps, format, packet_max, ibox_version, phone_work_mode (pycarplay, FastCarPlay, node-carplay).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub format: u32,
    pub packet_max: u32,
    pub ibox_version: u32,
    pub phone_work_mode: u32,
}

impl Open {
    /// The defaults all three hosts send, with our panel size and a Pi 3 friendly 30 fps.
    pub fn for_panel(width: u32, height: u32, fps: u32) -> Self {
        Self {
            width,
            height,
            fps,
            format: 5,
            packet_max: 49152,
            ibox_version: 2,
            phone_work_mode: 2,
        }
    }

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        exact_len(payload, 28)?;
        Ok(Self {
            width: read_u32(payload, 0)?,
            height: read_u32(payload, 4)?,
            fps: read_u32(payload, 8)?,
            format: read_u32(payload, 12)?,
            packet_max: read_u32(payload, 16)?,
            ibox_version: read_u32(payload, 20)?,
            phone_work_mode: read_u32(payload, 24)?,
        })
    }

    pub fn payload(&self) -> Vec<u8> {
        u32s(&[
            self.width,
            self.height,
            self.fps,
            self.format,
            self.packet_max,
            self.ibox_version,
            self.phone_work_mode,
        ])
    }

    pub fn encode(&self) -> Vec<u8> {
        frame(MessageType::Open, &self.payload())
    }
}

/// Touch action codes from pycarplay and node-carplay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchAction {
    Down = 14,
    Move = 15,
    Up = 16,
}

impl TryFrom<u32> for TouchAction {
    type Error = ProtoError;
    fn try_from(v: u32) -> Result<Self, ProtoError> {
        match v {
            14 => Ok(Self::Down),
            15 => Ok(Self::Move),
            16 => Ok(Self::Up),
            other => Err(ProtoError::BadValue {
                field: "touch action",
                value: other,
            }),
        }
    }
}

/// Host to dongle. X and Y are scaled 0..=10000 regardless of screen size, then a u32 that
/// every host sends as 0 (pycarplay).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch {
    pub action: TouchAction,
    pub x: u32,
    pub y: u32,
}

impl Touch {
    pub const SCALE: u32 = 10_000;

    /// Map a raw panel coordinate onto the dongle's 0..=10000 range.
    pub fn from_panel(action: TouchAction, x: u32, y: u32, width: u32, height: u32) -> Self {
        let scale = |v: u32, max: u32| {
            ((v.min(max) as u64 * Self::SCALE as u64) / max.max(1) as u64) as u32
        };
        Self {
            action,
            x: scale(x, width),
            y: scale(y, height),
        }
    }

    /// Only accepts the layout we send (last u32 is 0), so a parsed Touch re-encodes exactly.
    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        exact_len(payload, 16)?;
        let last = read_u32(payload, 12)?;
        if last != 0 {
            return Err(ProtoError::BadValue {
                field: "touch trailing u32",
                value: last,
            });
        }
        Ok(Self {
            action: TouchAction::try_from(read_u32(payload, 0)?)?,
            x: read_u32(payload, 4)?,
            y: read_u32(payload, 8)?,
        })
    }

    pub fn payload(&self) -> Vec<u8> {
        u32s(&[self.action as u32, self.x, self.y, 0])
    }

    pub fn encode(&self) -> Vec<u8> {
        frame(MessageType::Touch, &self.payload())
    }
}

/// Dongle to host. 20 byte sub header (width, height, flags, two u32s nobody has decoded),
/// then H.264 for format 5 (pycarplay; FastCarPlay skips the same 20 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoData {
    pub width: u32,
    pub height: u32,
    pub flags: u32,
    pub unknown_3: u32,
    pub unknown_4: u32,
    pub h264: Vec<u8>,
}

impl VideoData {
    pub const SUB_HEADER: usize = 20;

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        let sub = Self::sub_header(payload)?;
        Ok(Self::assemble(sub, payload[Self::SUB_HEADER..].to_vec()))
    }

    /// Takes the payload by value so the H.264 isn't copied, and hands it back untouched if
    /// it's too short to be VideoData.
    pub(crate) fn from_vec(mut payload: Vec<u8>) -> Result<Self, Vec<u8>> {
        let Ok(sub) = Self::sub_header(&payload) else {
            return Err(payload);
        };
        let h264 = payload.split_off(Self::SUB_HEADER);
        Ok(Self::assemble(sub, h264))
    }

    fn sub_header(payload: &[u8]) -> Result<[u32; 5], ProtoError> {
        if payload.len() < Self::SUB_HEADER {
            return Err(ProtoError::Short {
                needed: Self::SUB_HEADER,
                got: payload.len(),
            });
        }
        Ok([
            read_u32(payload, 0)?,
            read_u32(payload, 4)?,
            read_u32(payload, 8)?,
            read_u32(payload, 12)?,
            read_u32(payload, 16)?,
        ])
    }

    fn assemble(sub: [u32; 5], h264: Vec<u8>) -> Self {
        let [width, height, flags, unknown_3, unknown_4] = sub;
        Self {
            width,
            height,
            flags,
            unknown_3,
            unknown_4,
            h264,
        }
    }

    pub fn payload(&self) -> Vec<u8> {
        let mut out = u32s(&[
            self.width,
            self.height,
            self.flags,
            self.unknown_3,
            self.unknown_4,
        ]);
        out.extend_from_slice(&self.h264);
        out
    }
}

/// Dongle to host (and host to dongle for mic). decode_type picks the sample format, volume is
/// an f32, audio_type is the stream (`MAIN` or `NAV`). What follows is PCM, a 1 byte command or
/// a 4 byte ramp time; `kind()` tells them apart (docs/PROTOCOL.md "Audio streams").
#[derive(Debug, Clone, PartialEq)]
pub struct AudioData {
    pub decode_type: u32,
    pub volume: f32,
    pub audio_type: u32,
    pub rest: Vec<u8>,
}

/// What an AudioData carries, decided by the length after the 12 byte sub header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioKind<'a> {
    /// Interleaved signed 16 bit little endian samples in `AudioData::format(decode_type)`.
    Pcm(&'a [u8]),
    /// One byte, an `AudioCommand` value.
    Command(u8),
    /// Ramp this stream to `level` (the header's volume) over `ramp_s` seconds. The dongle
    /// uses it to duck music under nav prompts.
    Volume { level: f32, ramp_s: f32 },
}

/// Values of `AudioKind::Command`. Names from node-carplay; every one we use was seen in our
/// captures (docs/PROTOCOL.md "Audio streams").
pub struct AudioCommand;

impl AudioCommand {
    pub const OUTPUT_START: u8 = 1;
    pub const OUTPUT_STOP: u8 = 2;
    pub const INPUT_CONFIG: u8 = 3;
    pub const CALL_START: u8 = 4;
    pub const CALL_STOP: u8 = 5;
    pub const NAV_START: u8 = 6;
    pub const NAV_STOP: u8 = 7;
    pub const SIRI_START: u8 = 8;
    pub const SIRI_STOP: u8 = 9;
    pub const MEDIA_START: u8 = 10;
    pub const MEDIA_STOP: u8 = 11;
    pub const ALERT_START: u8 = 12;
    pub const ALERT_STOP: u8 = 13;
    /// Seen on the nav stream after each prompt, just before OUTPUT_STOP. Meaning unknown.
    pub const UNKNOWN_16: u8 = 16;
}

impl AudioData {
    pub const SUB_HEADER: usize = 12;
    /// `audio_type` of the main stream: music, Siri, calls.
    pub const MAIN: u32 = 1;
    /// `audio_type` of the navigation prompt stream, which plays over MAIN.
    pub const NAV: u32 = 2;
    /// `audio_type` the host uses for microphone audio it sends (node-carplay SendAudio).
    pub const MIC: u32 = 3;
    /// decode_type of mic audio: 16 kHz mono S16LE.
    pub const MIC_DECODE_TYPE: u32 = 5;

    /// Host to dongle: microphone samples (16 kHz mono S16LE), sent while the dongle has
    /// asked for the mic (CarPlay command 1 until 2). Layout from node-carplay SendAudio.
    pub fn mic(pcm: &[u8]) -> Self {
        Self {
            decode_type: Self::MIC_DECODE_TYPE,
            volume: 0.0,
            audio_type: Self::MIC,
            rest: pcm.to_vec(),
        }
    }

    pub fn kind(&self) -> AudioKind<'_> {
        match self.rest.as_slice() {
            [c] => AudioKind::Command(*c),
            &[a, b, c, d] => AudioKind::Volume {
                level: self.volume,
                ramp_s: f32::from_le_bytes([a, b, c, d]),
            },
            pcm => AudioKind::Pcm(pcm),
        }
    }

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        if payload.len() < Self::SUB_HEADER {
            return Err(ProtoError::Short {
                needed: Self::SUB_HEADER,
                got: payload.len(),
            });
        }
        Ok(Self {
            decode_type: read_u32(payload, 0)?,
            volume: f32::from_bits(read_u32(payload, 4)?),
            audio_type: read_u32(payload, 8)?,
            rest: payload[Self::SUB_HEADER..].to_vec(),
        })
    }

    pub fn payload(&self) -> Vec<u8> {
        let mut out = u32s(&[self.decode_type, self.volume.to_bits(), self.audio_type]);
        out.extend_from_slice(&self.rest);
        out
    }

    /// (sample rate, channels) for a decode_type, per pycarplay's table.
    pub fn format(decode_type: u32) -> Option<(u32, u16)> {
        Some(match decode_type {
            1 | 2 => (44_100, 2),
            3 => (8_000, 1),
            4 => (48_000, 2),
            5 => (16_000, 1),
            6 => (24_000, 1),
            7 => (16_000, 2),
            _ => return None,
        })
    }
}

/// Host to dongle: write a file on the dongle. u32 name length (counting the NUL), the
/// NUL terminated ASCII path, u32 content length, content. pycarplay, FastCarPlay and
/// node-carplay all agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendFile {
    pub path: String,
    pub content: Vec<u8>,
}

impl SendFile {
    /// All three hosts refuse string files longer than this.
    pub const MAX_STRING: usize = 16;

    /// A file holding one little endian u32, e.g. `/tmp/screen_dpi`.
    pub fn int(path: &str, value: u32) -> Self {
        Self {
            path: path.to_owned(),
            content: value.to_le_bytes().to_vec(),
        }
    }

    /// A file holding ASCII text with no terminator, e.g. `/etc/box_name`.
    pub fn string(path: &str, value: &str) -> Result<Self, ProtoError> {
        if !value.is_ascii() {
            return Err(ProtoError::NotAscii);
        }
        if value.len() > Self::MAX_STRING {
            return Err(ProtoError::StringTooLong {
                len: value.len(),
                max: Self::MAX_STRING,
            });
        }
        Ok(Self {
            path: path.to_owned(),
            content: value.as_bytes().to_vec(),
        })
    }

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        let name_len = read_u32(payload, 0)? as usize;
        let name_end = 4usize.saturating_add(name_len);
        let name = payload.get(4..name_end).ok_or(ProtoError::Short {
            needed: name_end,
            got: payload.len(),
        })?;
        let (path, nul) = name.split_at(name.len().saturating_sub(1));
        if nul != [0] || !path.is_ascii() {
            return Err(ProtoError::NotAscii);
        }
        let content_len = read_u32(payload, name_end)? as usize;
        let content = &payload[name_end + 4..];
        exact_len(content, content_len)?;
        Ok(Self {
            path: String::from_utf8_lossy(path).into_owned(),
            content: content.to_vec(),
        })
    }

    pub fn payload(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.path.len() + 1 + self.content.len());
        out.extend_from_slice(&(self.path.len() as u32 + 1).to_le_bytes());
        out.extend_from_slice(self.path.as_bytes());
        out.push(0);
        out.extend_from_slice(&(self.content.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.content);
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        frame(MessageType::SendFile, &self.payload())
    }
}

/// Dongle to host: a phone was plugged in. u32 phone type, then a u32 wifi flag when the
/// payload is 8 bytes (pycarplay, node-carplay).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plugged {
    pub phone_type: u32,
    pub wifi: Option<u32>,
}

impl Plugged {
    /// node-carplay's PhoneType.CarPlay.
    pub const CARPLAY: u32 = 3;

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        match payload.len() {
            4 => Ok(Self {
                phone_type: read_u32(payload, 0)?,
                wifi: None,
            }),
            8 => Ok(Self {
                phone_type: read_u32(payload, 0)?,
                wifi: Some(read_u32(payload, 4)?),
            }),
            got => Err(ProtoError::Length { expected: 4, got }),
        }
    }

    pub fn payload(&self) -> Vec<u8> {
        match self.wifi {
            Some(w) => u32s(&[self.phone_type, w]),
            None => u32s(&[self.phone_type]),
        }
    }
}

/// Type 8 in both directions: one u32 command or button. pycarplay calls the message CarPlay,
/// node-carplay Command, FastCarPlay Control. Values are in PROTOCOL.md "Commands".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarPlay(pub u32);

impl CarPlay {
    /// Dongle to host: the phone opened the mic (Siri or a call); send mic audio until
    /// `STOP_RECORD`. node-carplay startRecordAudio, seen in our captures.
    pub const START_RECORD: u32 = 1;
    /// node-carplay stopRecordAudio.
    pub const STOP_RECORD: u32 = 2;
    pub const SIRI: u32 = 5;
    /// Use the host's microphone (pycarplay, node-carplay, FastCarPlay).
    pub const CAR_MIC: u32 = 7;
    /// Use the dongle's own microphone (node-carplay, FastCarPlay).
    pub const BOX_MIC: u32 = 15;
    /// Host to dongle: ask for a video key frame. node-carplay CommandMapping.frame; its
    /// CarplayNode sends it every 5 s once a CarPlay phone is plugged.
    pub const FRAME: u32 = 12;
    /// Phone sends audio to the car over Bluetooth instead of USB (node-carplay, FastCarPlay).
    pub const AUDIO_TRANSFER_ON: u32 = 22;
    /// Audio comes over USB (node-carplay, FastCarPlay).
    pub const AUDIO_TRANSFER_OFF: u32 = 23;
    /// Wi-Fi band for wireless CarPlay: 2.4 GHz (node-carplay, FastCarPlay).
    pub const WIFI_24G: u32 = 24;
    /// Wi-Fi band for wireless CarPlay: 5 GHz (node-carplay, FastCarPlay).
    pub const WIFI_5G: u32 = 25;
    pub const HOME: u32 = 200;
    /// pycarplay SupportWifi, node-carplay wifiEnable. The dongle also sends it to us.
    pub const WIFI_ENABLE: u32 = 1000;
    /// node-carplay wifiConnect, FastCarPlay autoconnect. Both send it after the boot
    /// sequence; node waits a second first.
    pub const WIFI_CONNECT: u32 = 1002;

    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        exact_len(payload, 4)?;
        Ok(Self(read_u32(payload, 0)?))
    }

    pub fn payload(&self) -> Vec<u8> {
        self.0.to_le_bytes().to_vec()
    }

    pub fn encode(&self) -> Vec<u8> {
        frame(MessageType::CarPlay, &self.payload())
    }
}

/// Dongle to host: firmware version, ASCII. pycarplay pads it to 32 bytes with NULs. We keep
/// the raw bytes so it re-encodes exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoftwareVersion {
    pub raw: Vec<u8>,
}

impl SoftwareVersion {
    pub fn parse(payload: &[u8]) -> Result<Self, ProtoError> {
        Ok(Self {
            raw: payload.to_vec(),
        })
    }

    /// The version text with NUL padding trimmed.
    pub fn version(&self) -> String {
        String::from_utf8_lossy(&self.raw)
            .trim_end_matches('\0')
            .to_owned()
    }

    pub fn payload(&self) -> Vec<u8> {
        self.raw.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HEADER_LEN, Message};

    fn u32s(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn open_is_header_plus_28_bytes() {
        let bytes = Open::for_panel(1024, 600, 30).encode();
        assert_eq!(bytes.len(), 16 + 28);
        let h = Header::decode(&bytes).unwrap();
        assert_eq!(h.msg_type, MessageType::Open);
        assert_eq!(h.payload_len, 28);
        assert_eq!(read_u32(&bytes, 16).unwrap(), 1024);
        assert_eq!(read_u32(&bytes, 20).unwrap(), 600);
        assert_eq!(read_u32(&bytes, 24).unwrap(), 30);
    }

    #[test]
    fn open_parses_the_dongles_echo() {
        let payload = u32s(&[1024, 600, 30, 5, 49152, 2, 2]);
        assert_eq!(
            Open::parse(&payload).unwrap(),
            Open::for_panel(1024, 600, 30)
        );
        assert!(Open::parse(&payload[..24]).is_err());
    }

    #[test]
    fn touch_scales_to_ten_thousand() {
        let t = Touch::from_panel(TouchAction::Down, 1024, 300, 1024, 600);
        assert_eq!((t.x, t.y), (10_000, 5_000));
        let bytes = t.encode();
        assert_eq!(read_u32(&bytes, 16).unwrap(), 14);
    }

    #[test]
    fn touch_parses_and_rejects_unknown_actions() {
        let t = Touch::parse(&u32s(&[15, 100, 200, 0])).unwrap();
        assert_eq!((t.action, t.x, t.y), (TouchAction::Move, 100, 200));
        assert!(Touch::parse(&u32s(&[99, 100, 200, 0])).is_err());
    }

    #[test]
    fn video_sub_header_splits_off_h264() {
        let mut p = u32s(&[1024, 600, 0, 7, 9]);
        p.extend_from_slice(&[0, 0, 0, 1, 0x67]);
        let v = VideoData::parse(&p).unwrap();
        assert_eq!((v.width, v.height), (1024, 600));
        assert_eq!((v.unknown_3, v.unknown_4), (7, 9));
        assert_eq!(v.h264, [0, 0, 0, 1, 0x67]);
        assert_eq!(v.payload(), p);
    }

    #[test]
    fn video_frame_reads_header_then_payload() {
        let mut payload = u32s(&[1024, 600, 2, 0, 0]);
        payload.extend_from_slice(&[0, 0, 0, 1, 0x65, 0xaa]);
        let mut frame = Header::new(MessageType::VideoData, payload.len() as u32)
            .encode()
            .to_vec();
        frame.extend_from_slice(&payload);

        let h = Header::decode(&frame).unwrap();
        assert_eq!(h.msg_type, MessageType::VideoData);
        assert_eq!(h.payload_len as usize, frame.len() - HEADER_LEN);
        let v = VideoData::parse(&frame[HEADER_LEN..]).unwrap();
        assert_eq!((v.width, v.height, v.flags), (1024, 600, 2));
        assert_eq!(v.h264, [0, 0, 0, 1, 0x65, 0xaa]);
    }

    #[test]
    fn video_shorter_than_sub_header_is_an_error() {
        assert_eq!(
            VideoData::parse(&[0u8; 19]),
            Err(ProtoError::Short {
                needed: 20,
                got: 19
            })
        );
    }

    #[test]
    fn audio_sub_header_splits_off_pcm() {
        let mut p = Vec::new();
        p.extend_from_slice(&4u32.to_le_bytes());
        p.extend_from_slice(&0.5f32.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        p.extend_from_slice(&[0x10, 0x20, 0x30, 0x40]);
        let a = AudioData::parse(&p).unwrap();
        assert_eq!(a.decode_type, 4);
        assert_eq!(a.volume, 0.5);
        assert_eq!(a.audio_type, 1);
        assert_eq!(a.rest, [0x10, 0x20, 0x30, 0x40]);
        assert_eq!(a.payload(), p);
    }

    fn audio(volume: f32, rest: &[u8]) -> AudioData {
        AudioData {
            decode_type: 2,
            volume,
            audio_type: AudioData::MAIN,
            rest: rest.to_vec(),
        }
    }

    #[test]
    fn audio_one_byte_is_a_command() {
        assert_eq!(
            audio(0.0, &[10]).kind(),
            AudioKind::Command(AudioCommand::MEDIA_START)
        );
    }

    #[test]
    fn audio_four_bytes_is_a_volume_ramp() {
        // Captured: volume 0.2, then 00 00 00 3f = 0.5 s.
        assert_eq!(
            audio(0.2, &[0, 0, 0, 0x3f]).kind(),
            AudioKind::Volume {
                level: 0.2,
                ramp_s: 0.5
            }
        );
    }

    #[test]
    fn audio_anything_else_is_pcm() {
        let pcm = [0u8; 960];
        assert_eq!(audio(0.0, &pcm).kind(), AudioKind::Pcm(&pcm));
        assert_eq!(audio(0.0, &[]).kind(), AudioKind::Pcm(&[]));
    }

    #[test]
    fn record_commands_match_node_carplay() {
        assert_eq!((CarPlay::START_RECORD, CarPlay::STOP_RECORD), (1, 2));
        let start = Message::CarPlay(CarPlay(CarPlay::START_RECORD)).encode();
        assert_eq!(&start[HEADER_LEN..], &1u32.to_le_bytes());
    }

    #[test]
    fn frame_request_matches_node_carplay() {
        // node-carplay CommandMapping.frame = 12, sent as a plain type 8 u32.
        assert_eq!(CarPlay::FRAME, 12);
        let m = Message::CarPlay(CarPlay(CarPlay::FRAME)).encode();
        assert_eq!(&m[HEADER_LEN..], &12u32.to_le_bytes());
    }

    #[test]
    fn mic_audio_matches_node_carplay_send_audio() {
        // node-carplay SendAudio: u32 5 (16 kHz mono), f32 0.0, u32 3, then S16LE samples.
        let a = AudioData::mic(&[0x01, 0x02, 0x03, 0x04]);
        let mut want = 5u32.to_le_bytes().to_vec();
        want.extend_from_slice(&0.0f32.to_le_bytes());
        want.extend_from_slice(&3u32.to_le_bytes());
        want.extend_from_slice(&[0x01, 0x02, 0x03, 0x04]);
        assert_eq!(a.payload(), want);
        assert_eq!(a.audio_type, AudioData::MIC);
        assert_eq!(AudioData::format(a.decode_type), Some((16_000, 1)));
        let bytes = Message::AudioData(a).encode();
        assert_eq!(&bytes[8..12], &7u32.to_le_bytes(), "type 7, AudioData");
    }

    #[test]
    fn audio_shorter_than_sub_header_is_an_error() {
        assert!(matches!(
            AudioData::parse(&[0u8; 11]),
            Err(ProtoError::Short { needed: 12, .. })
        ));
    }

    #[test]
    fn audio_formats_match_pycarplay() {
        assert_eq!(AudioData::format(4), Some((48_000, 2)));
        assert_eq!(AudioData::format(5), Some((16_000, 1)));
        assert_eq!(AudioData::format(99), None);
    }

    #[test]
    fn send_file_int_matches_the_shared_layout() {
        // pycarplay _send_int, FastCarPlay File(int), node-carplay SendNumber all agree.
        let f = SendFile::int("/tmp/screen_dpi", 160);
        let mut want = 16u32.to_le_bytes().to_vec(); // 15 chars plus the NUL
        want.extend_from_slice(b"/tmp/screen_dpi\0");
        want.extend_from_slice(&4u32.to_le_bytes());
        want.extend_from_slice(&160u32.to_le_bytes());
        assert_eq!(f.payload(), want);

        let bytes = f.encode();
        let h = Header::decode(&bytes).unwrap();
        assert_eq!(h.msg_type, MessageType::SendFile);
        assert_eq!(h.payload_len as usize, want.len());
        assert_eq!(&bytes[HEADER_LEN..], want);
    }

    #[test]
    fn send_file_string_has_no_terminator() {
        let f = SendFile::string("/etc/box_name", "carplay-pi3").unwrap();
        let p = f.payload();
        let content_len_at = 4 + "/etc/box_name\0".len();
        assert_eq!(read_u32(&p, content_len_at).unwrap(), 11);
        assert_eq!(&p[content_len_at + 4..], b"carplay-pi3");
    }

    #[test]
    fn send_file_string_over_16_bytes_is_refused() {
        assert_eq!(
            SendFile::string("/etc/box_name", "seventeen chars!!"),
            Err(ProtoError::StringTooLong { len: 17, max: 16 })
        );
        assert!(SendFile::string("/etc/box_name", "sixteen chars!!!").is_ok());
        assert_eq!(
            SendFile::string("/etc/box_name", "café"),
            Err(ProtoError::NotAscii)
        );
    }

    #[test]
    fn send_file_parses_what_it_encodes() {
        let f = SendFile::int("/tmp/night_mode", 1);
        assert_eq!(SendFile::parse(&f.payload()).unwrap(), f);
    }

    #[test]
    fn send_file_with_wrong_content_length_is_an_error() {
        let mut p = SendFile::int("/tmp/night_mode", 1).payload();
        p.push(0xff);
        assert!(SendFile::parse(&p).is_err());
    }

    #[test]
    fn plugged_with_and_without_wifi_flag() {
        let wired = Plugged::parse(&u32s(&[3])).unwrap();
        assert_eq!(
            wired,
            Plugged {
                phone_type: Plugged::CARPLAY,
                wifi: None
            }
        );
        let wifi = Plugged::parse(&u32s(&[3, 1])).unwrap();
        assert_eq!(wifi.wifi, Some(1));
        assert_eq!(wifi.payload(), u32s(&[3, 1]));
        assert!(Plugged::parse(&[1, 2]).is_err());
    }

    #[test]
    fn carplay_command_is_one_u32() {
        let c = CarPlay(CarPlay::AUDIO_TRANSFER_OFF);
        assert_eq!(c.payload(), 23u32.to_le_bytes());
        assert_eq!(
            CarPlay::parse(&u32s(&[7])).unwrap(),
            CarPlay(CarPlay::CAR_MIC)
        );
        assert!(CarPlay::parse(&u32s(&[7, 7])).is_err());
    }

    #[test]
    fn wifi_commands_match_node_and_fastcarplay() {
        assert_eq!(CarPlay(CarPlay::WIFI_24G).payload(), 24u32.to_le_bytes());
        assert_eq!(CarPlay(CarPlay::WIFI_5G).payload(), 25u32.to_le_bytes());
        assert_eq!(
            CarPlay(CarPlay::WIFI_ENABLE).payload(),
            1000u32.to_le_bytes()
        );
        assert_eq!(
            CarPlay(CarPlay::WIFI_CONNECT).payload(),
            1002u32.to_le_bytes()
        );
    }

    #[test]
    fn software_version_trims_nul_padding() {
        let mut p = b"2025.02.25.1521CAY".to_vec();
        p.resize(32, 0);
        let v = SoftwareVersion::parse(&p).unwrap();
        assert_eq!(v.version(), "2025.02.25.1521CAY");
        assert_eq!(v.payload(), p);
    }
}
