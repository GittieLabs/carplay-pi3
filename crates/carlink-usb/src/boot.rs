//! What the host sends right after opening the dongle. docs/PROTOCOL.md "What we send" has
//! the sources for each value and where they disagree.

use std::time::Duration;

use carlink_proto::{CarPlay, Message, Open, ProtoError, SendFile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// `/tmp/screen_dpi`. 160 in pycarplay and node-carplay.
    pub dpi: u32,
    /// `/tmp/night_mode`. 0 day, 1 night (all three hosts), 2 auto (FastCarPlay).
    pub night_mode: u32,
    /// `/tmp/hand_drive_mode`. 0 left hand drive, 1 right.
    pub hand_drive_mode: u32,
    /// `/tmp/charge_mode`. pycarplay 0, node-carplay 1, FastCarPlay 2 (0 is "weak charge").
    pub charge_mode: u32,
    /// `/etc/box_name`, ASCII, 16 bytes at most.
    pub box_name: String,
    /// Which mic the phone hears: `CarPlay::CAR_MIC` (the host sends it, M5) or
    /// `CarPlay::BOX_MIC` (the dongle's own, if it has one).
    pub mic: u32,
    /// Where the phone's audio goes: `CarPlay::AUDIO_TRANSFER_OFF` (over USB to us, the
    /// default) or `AUDIO_TRANSFER_ON` (node-carplay: over Bluetooth to the car instead).
    pub audio_transfer: u32,
    /// Wireless CarPlay band, `CarPlay::WIFI_5G` or `WIFI_24G`. `None` sends no Wi-Fi
    /// commands. Our A15W dongle won't connect to a paired phone without them.
    pub wifi_band: Option<u32>,
    /// How long after the boot sequence to send Wi-Fi connect. node-carplay waits 1 s.
    pub connect_delay: Duration,
}

impl BootConfig {
    pub fn for_panel(width: u32, height: u32, fps: u32) -> Self {
        Self {
            width,
            height,
            fps,
            dpi: 160,
            night_mode: 0,
            hand_drive_mode: 0,
            charge_mode: 2,
            box_name: "carplay-pi3".into(),
            mic: CarPlay::CAR_MIC,
            audio_transfer: CarPlay::AUDIO_TRANSFER_OFF,
            wifi_band: Some(CarPlay::WIFI_5G),
            connect_delay: Duration::from_secs(1),
        }
    }

    /// The boot messages in the order they go out. The heartbeat starts after these.
    pub fn messages(&self) -> Result<Vec<Message>, ProtoError> {
        let mut msgs = vec![
            Message::SendFile(SendFile::int("/tmp/screen_dpi", self.dpi)),
            Message::Open(Open::for_panel(self.width, self.height, self.fps)),
            Message::SendFile(SendFile::int("/tmp/night_mode", self.night_mode)),
            Message::SendFile(SendFile::int("/tmp/hand_drive_mode", self.hand_drive_mode)),
            Message::SendFile(SendFile::int("/tmp/charge_mode", self.charge_mode)),
            Message::SendFile(SendFile::string("/etc/box_name", &self.box_name)?),
            Message::CarPlay(CarPlay(self.mic)),
            Message::CarPlay(CarPlay(self.audio_transfer)),
        ];
        if let Some(band) = self.wifi_band {
            msgs.push(Message::CarPlay(CarPlay(CarPlay::WIFI_ENABLE)));
            msgs.push(Message::CarPlay(CarPlay(band)));
        }
        Ok(msgs)
    }

    /// Sent `connect_delay` after the boot sequence, as node-carplay does.
    pub fn connect_messages(&self) -> Vec<Message> {
        match self.wifi_band {
            Some(_) => vec![Message::CarPlay(CarPlay(CarPlay::WIFI_CONNECT))],
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carlink_proto::{CarPlay, Message, Open, SendFile};

    #[test]
    fn boot_sequence_matches_protocol_md() {
        let msgs = BootConfig::for_panel(1024, 600, 30).messages().unwrap();
        assert_eq!(
            msgs,
            vec![
                Message::SendFile(SendFile::int("/tmp/screen_dpi", 160)),
                Message::Open(Open::for_panel(1024, 600, 30)),
                Message::SendFile(SendFile::int("/tmp/night_mode", 0)),
                Message::SendFile(SendFile::int("/tmp/hand_drive_mode", 0)),
                Message::SendFile(SendFile::int("/tmp/charge_mode", 2)),
                Message::SendFile(SendFile::string("/etc/box_name", "carplay-pi3").unwrap()),
                Message::CarPlay(CarPlay(CarPlay::CAR_MIC)),
                Message::CarPlay(CarPlay(CarPlay::AUDIO_TRANSFER_OFF)),
                Message::CarPlay(CarPlay(CarPlay::WIFI_ENABLE)),
                Message::CarPlay(CarPlay(CarPlay::WIFI_5G)),
            ]
        );
    }

    #[test]
    fn wifi_connect_follows_a_second_later() {
        let cfg = BootConfig::for_panel(1024, 600, 30);
        assert_eq!(
            cfg.connect_messages(),
            vec![Message::CarPlay(CarPlay(CarPlay::WIFI_CONNECT))]
        );
        assert_eq!(cfg.connect_delay, std::time::Duration::from_secs(1));
    }

    #[test]
    fn no_wifi_band_means_no_wifi_messages() {
        let mut cfg = BootConfig::for_panel(1024, 600, 30);
        cfg.wifi_band = None;
        let msgs = cfg.messages().unwrap();
        assert_eq!(
            msgs.last(),
            Some(&Message::CarPlay(CarPlay(CarPlay::AUDIO_TRANSFER_OFF)))
        );
        assert!(cfg.connect_messages().is_empty());
    }

    #[test]
    fn box_mic_replaces_car_mic() {
        let mut cfg = BootConfig::for_panel(1024, 600, 30);
        cfg.mic = CarPlay::BOX_MIC;
        let msgs = cfg.messages().unwrap();
        assert!(msgs.contains(&Message::CarPlay(CarPlay(CarPlay::BOX_MIC))));
        assert!(!msgs.contains(&Message::CarPlay(CarPlay(CarPlay::CAR_MIC))));
    }

    #[test]
    fn audio_transfer_on_replaces_off() {
        let mut cfg = BootConfig::for_panel(1024, 600, 30);
        assert_eq!(
            cfg.audio_transfer,
            CarPlay::AUDIO_TRANSFER_OFF,
            "USB audio by default"
        );
        cfg.audio_transfer = CarPlay::AUDIO_TRANSFER_ON;
        let msgs = cfg.messages().unwrap();
        assert!(msgs.contains(&Message::CarPlay(CarPlay(CarPlay::AUDIO_TRANSFER_ON))));
        assert!(!msgs.contains(&Message::CarPlay(CarPlay(CarPlay::AUDIO_TRANSFER_OFF))));
    }

    #[test]
    fn a_box_name_over_16_bytes_is_an_error_not_a_panic() {
        let mut cfg = BootConfig::for_panel(1024, 600, 30);
        cfg.box_name = "a name that is far too long".into();
        assert!(cfg.messages().is_err());
    }
}
