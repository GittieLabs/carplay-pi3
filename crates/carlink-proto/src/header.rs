use crate::{MessageType, ProtoError, read_u32};

/// Classic framing magic, from pycarplay protocol.py.
pub const MAGIC: u32 = 0x55aa_55aa;
/// Newer firmware can switch to an encrypted framing with this magic (FastCarPlay README).
/// We recognise it so we fail loudly instead of reading garbage.
pub const MAGIC_ENCRYPTED: u32 = 0x55bb_55bb;
pub const HEADER_LEN: usize = 16;

/// 16 byte little endian header: magic, payload length, type, and type XOR 0xffffffff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub msg_type: MessageType,
    pub payload_len: u32,
}

impl Header {
    pub fn new(msg_type: MessageType, payload_len: u32) -> Self {
        Self {
            msg_type,
            payload_len,
        }
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let t: u32 = self.msg_type.into();
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        out[4..8].copy_from_slice(&self.payload_len.to_le_bytes());
        out[8..12].copy_from_slice(&t.to_le_bytes());
        out[12..16].copy_from_slice(&(!t).to_le_bytes());
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtoError> {
        if buf.len() < HEADER_LEN {
            return Err(ProtoError::Short {
                needed: HEADER_LEN,
                got: buf.len(),
            });
        }
        match read_u32(buf, 0)? {
            MAGIC => {}
            MAGIC_ENCRYPTED => return Err(ProtoError::Encrypted),
            other => return Err(ProtoError::BadMagic(other)),
        }
        let payload_len = read_u32(buf, 4)?;
        let t = read_u32(buf, 8)?;
        let check = read_u32(buf, 12)?;
        if check != !t {
            return Err(ProtoError::TypeCheck { msg_type: t, check });
        }
        Ok(Self {
            msg_type: MessageType::from(t),
            payload_len,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_header_round_trips() {
        let h = Header::new(MessageType::Heartbeat, 0);
        let bytes = h.encode();
        assert_eq!(&bytes[0..4], &[0xaa, 0x55, 0xaa, 0x55]);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 170);
        assert_eq!(Header::decode(&bytes).unwrap(), h);
    }

    #[test]
    fn rejects_bad_type_check() {
        let mut bytes = Header::new(MessageType::Open, 28).encode();
        bytes[12] ^= 1;
        assert!(matches!(
            Header::decode(&bytes),
            Err(ProtoError::TypeCheck { .. })
        ));
    }

    #[test]
    fn flags_encrypted_firmware() {
        let mut bytes = Header::new(MessageType::Open, 0).encode();
        bytes[0..4].copy_from_slice(&MAGIC_ENCRYPTED.to_le_bytes());
        assert_eq!(Header::decode(&bytes), Err(ProtoError::Encrypted));
    }

    #[test]
    fn short_buffer_is_an_error() {
        assert!(matches!(
            Header::decode(&[0u8; 8]),
            Err(ProtoError::Short { .. })
        ));
    }
}
