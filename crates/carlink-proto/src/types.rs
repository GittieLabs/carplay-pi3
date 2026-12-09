/// Message type codes, from pycarplay protocol.py. Unknown codes are kept, not dropped,
/// so carlink-dump can log them while we learn the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageType {
    Open,
    Plugged,
    Unplugged,
    Touch,
    VideoData,
    AudioData,
    CarPlay,
    BluetoothAddress,
    BluetoothPin,
    ManufacturerInfo,
    MultiTouch,
    SendFile,
    Heartbeat,
    SoftwareVersion,
    Unknown(u32),
}

impl From<u32> for MessageType {
    fn from(v: u32) -> Self {
        use MessageType::*;
        match v {
            1 => Open,
            2 => Plugged,
            4 => Unplugged,
            5 => Touch,
            6 => VideoData,
            7 => AudioData,
            8 => CarPlay,
            10 => BluetoothAddress,
            12 => BluetoothPin,
            20 => ManufacturerInfo,
            23 => MultiTouch,
            153 => SendFile,
            170 => Heartbeat,
            204 => SoftwareVersion,
            other => Unknown(other),
        }
    }
}

impl From<MessageType> for u32 {
    fn from(t: MessageType) -> u32 {
        use MessageType::*;
        match t {
            Open => 1,
            Plugged => 2,
            Unplugged => 4,
            Touch => 5,
            VideoData => 6,
            AudioData => 7,
            CarPlay => 8,
            BluetoothAddress => 10,
            BluetoothPin => 12,
            ManufacturerInfo => 20,
            MultiTouch => 23,
            SendFile => 153,
            Heartbeat => 170,
            SoftwareVersion => 204,
            Unknown(v) => v,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MessageType;

    #[test]
    fn every_known_code_round_trips() {
        for code in [1u32, 2, 4, 5, 6, 7, 8, 10, 12, 20, 23, 153, 170, 204, 9999] {
            assert_eq!(u32::from(MessageType::from(code)), code);
        }
    }
}
