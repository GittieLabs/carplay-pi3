//! Message framing and payloads for Carlinkit "Auto Box" dongles (CPC200-CCPA and relatives).
//!
//! This crate does no I/O. It turns bytes into typed messages and back, so it builds and
//! tests anywhere, including your Mac with no dongle attached.
//!
//! Every constant here comes from a source listed in docs/PROTOCOL.md. Do not add fields
//! from guesswork; add them with a citation and a test.

mod frame;
mod header;
mod message;
mod messages;
mod types;

pub use frame::{Frame, FrameParser};
pub use header::{HEADER_LEN, Header, MAGIC, MAGIC_ENCRYPTED};
pub use message::Message;
pub use messages::{
    AudioCommand, AudioData, AudioKind, CarPlay, Open, Plugged, SendFile, SoftwareVersion, Touch,
    TouchAction, VideoData,
};
pub use types::MessageType;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProtoError {
    #[error("need {needed} bytes, got {got}")]
    Short { needed: usize, got: usize },
    #[error("bad magic 0x{0:08x}")]
    BadMagic(u32),
    #[error("encrypted framing (magic 0x55bb55bb) is not supported yet")]
    Encrypted,
    #[error("type check mismatch: type {msg_type}, check 0x{check:08x}")]
    TypeCheck { msg_type: u32, check: u32 },
    #[error("payload is {got} bytes, expected {expected}")]
    Length { expected: usize, got: usize },
    #[error("payload length {len} is over the {max} byte limit")]
    TooLong { len: usize, max: usize },
    #[error("unexpected {field} {value}")]
    BadValue { field: &'static str, value: u32 },
    #[error("string is {len} bytes, the dongle takes at most {max}")]
    StringTooLong { len: usize, max: usize },
    #[error("text must be ASCII")]
    NotAscii,
}

pub(crate) fn read_u32(buf: &[u8], at: usize) -> Result<u32, ProtoError> {
    let end = at + 4;
    let bytes = buf.get(at..end).ok_or(ProtoError::Short {
        needed: end,
        got: buf.len(),
    })?;
    Ok(u32::from_le_bytes(
        bytes.try_into().expect("slice is 4 bytes"),
    ))
}
