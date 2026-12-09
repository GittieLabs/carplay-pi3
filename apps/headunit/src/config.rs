//! headunit.toml. config/headunit.example.toml is the documented copy; the tests parse it so
//! the two can't drift apart.

use std::path::Path;

use carlink_proto::CarPlay;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub display: Display,
    #[serde(default)]
    pub dongle: Dongle,
    #[serde(default)]
    pub touch: Touch,
    #[serde(default)]
    pub audio: Audio,
    #[serde(default)]
    pub mic: Mic,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Mic {
    pub enabled: bool,
    /// ALSA capture device. Empty means use the first one found (not the loopback).
    pub alsa_device: String,
}

impl Default for Mic {
    fn default() -> Self {
        Self {
            enabled: true,
            alsa_device: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicDevice {
    /// Find one in /proc/asound, and keep looking until one is plugged in.
    Auto,
    Named(String),
}

impl Mic {
    /// Which mic to use, or `None` if it's turned off.
    pub fn device(&self) -> Option<MicDevice> {
        match (self.enabled, self.alsa_device.as_str()) {
            (false, _) => None,
            (true, "") => Some(MicDevice::Auto),
            (true, name) => Some(MicDevice::Named(name.to_owned())),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Audio {
    pub output: AudioOutput,
    /// The ALSA device for `output = "usb"`. `aplay -L` lists the names.
    pub alsa_device: String,
    /// Which way the phone sends its sound.
    pub transfer: AudioTransfer,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioTransfer {
    /// Over USB to us, played on `output` (command 23).
    #[default]
    Usb,
    /// Over the car's own Bluetooth (command 22). In the van (Dec 8, 2026) music, calls and
    /// Siri all used the stereo and its hands-free mic; docs/PROTOCOL.md "Bench findings".
    Bluetooth,
}

impl AudioTransfer {
    /// The CarPlay command that asks for this route at boot.
    pub fn command(self) -> u32 {
        match self {
            AudioTransfer::Usb => CarPlay::AUDIO_TRANSFER_OFF,
            AudioTransfer::Bluetooth => CarPlay::AUDIO_TRANSFER_ON,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioOutput {
    /// HDMI to the display, out its Earphone jack (docs/HARDWARE.md "Audio").
    #[default]
    Hdmi,
    /// A USB audio adapter, named by `alsa_device`.
    Usb,
    /// No sound.
    Off,
}

impl Audio {
    /// The ALSA device to open, or `None` for no sound.
    pub fn device(&self) -> Option<String> {
        match self.output {
            AudioOutput::Hdmi => Some("default:CARD=vc4hdmi".into()),
            AudioOutput::Usb if self.alsa_device.is_empty() => Some("default".into()),
            AudioOutput::Usb => Some(self.alsa_device.clone()),
            AudioOutput::Off => None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Display {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Dongle {
    /// 0 accepts 0x1520 or 0x1521.
    pub product_id: u16,
    /// Send the Wi-Fi commands so a paired phone connects wirelessly.
    pub wireless: bool,
}

impl Default for Dongle {
    fn default() -> Self {
        Self {
            product_id: 0,
            wireless: true,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Touch {
    device: String,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Touch {
    /// The configured panel, or `None` to use the first one found.
    pub fn device(&self) -> Option<&Path> {
        (!self.device.is_empty()).then(|| Path::new(&self.device))
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../../config/headunit.example.toml");

    #[test]
    fn the_example_config_parses() {
        let cfg = Config::parse(EXAMPLE).unwrap();
        assert_eq!(
            (cfg.display.width, cfg.display.height, cfg.display.fps),
            (1024, 600, 30)
        );
        assert_eq!(cfg.dongle.product_id, 0);
        assert!(cfg.dongle.wireless);
        assert_eq!(cfg.touch.device(), None);
        assert!(!cfg.touch.invert_x && !cfg.touch.invert_y);
    }

    #[test]
    fn missing_sections_take_defaults() {
        let cfg = Config::parse("[display]\nwidth = 800\nheight = 480\nfps = 30\n").unwrap();
        assert!(cfg.dongle.wireless);
        assert_eq!(cfg.dongle.product_id, 0);
        assert_eq!(cfg.touch.device(), None);
    }

    #[test]
    fn a_touch_device_path_is_kept() {
        let cfg = Config::parse(
            "[display]\nwidth = 1024\nheight = 600\nfps = 30\n[touch]\ndevice = \"/dev/input/event0\"\n",
        )
        .unwrap();
        assert_eq!(
            cfg.touch.device(),
            Some(std::path::Path::new("/dev/input/event0"))
        );
    }

    #[test]
    fn audio_defaults_to_the_display_jack() {
        let cfg = Config::parse(EXAMPLE).unwrap();
        assert_eq!(cfg.audio.device().as_deref(), Some("default:CARD=vc4hdmi"));
        let bare = Config::parse("[display]\nwidth = 1024\nheight = 600\nfps = 30\n").unwrap();
        assert_eq!(bare.audio.device().as_deref(), Some("default:CARD=vc4hdmi"));
    }

    #[test]
    fn usb_audio_uses_the_named_alsa_device_and_off_is_none() {
        let usb = Config::parse(
            "[display]\nwidth = 1024\nheight = 600\nfps = 30\n[audio]\noutput = \"usb\"\nalsa_device = \"default:CARD=Device\"\n",
        )
        .unwrap();
        assert_eq!(usb.audio.device().as_deref(), Some("default:CARD=Device"));
        let off = Config::parse(
            "[display]\nwidth = 1024\nheight = 600\nfps = 30\n[audio]\noutput = \"off\"\n",
        )
        .unwrap();
        assert_eq!(off.audio.device(), None);
        assert!(
            Config::parse(
                "[display]\nwidth = 1\nheight = 1\nfps = 1\n[audio]\noutput = \"bluetooth\"\n"
            )
            .is_err()
        );
    }

    #[test]
    fn audio_transfer_defaults_to_usb() {
        let cfg = Config::parse(EXAMPLE).unwrap();
        assert_eq!(cfg.audio.transfer, AudioTransfer::Usb);
        assert_eq!(cfg.audio.transfer.command(), CarPlay::AUDIO_TRANSFER_OFF);
        let bare = Config::parse("[display]\nwidth = 1024\nheight = 600\nfps = 30\n").unwrap();
        assert_eq!(bare.audio.transfer, AudioTransfer::Usb);
    }

    #[test]
    fn bluetooth_transfer_sends_command_22() {
        let cfg = Config::parse(
            "[display]\nwidth = 1\nheight = 1\nfps = 1\n[audio]\ntransfer = \"bluetooth\"\n",
        )
        .unwrap();
        assert_eq!(cfg.audio.transfer, AudioTransfer::Bluetooth);
        assert_eq!(cfg.audio.transfer.command(), 22);
        assert!(
            Config::parse(
                "[display]\nwidth = 1\nheight = 1\nfps = 1\n[audio]\ntransfer = \"fm\"\n"
            )
            .is_err()
        );
    }

    #[test]
    fn the_mic_is_on_and_auto_detected_by_default() {
        let cfg = Config::parse(EXAMPLE).unwrap();
        assert_eq!(cfg.mic.device(), Some(MicDevice::Auto));
        let bare = Config::parse("[display]\nwidth = 1024\nheight = 600\nfps = 30\n").unwrap();
        assert_eq!(bare.mic.device(), Some(MicDevice::Auto));
    }

    #[test]
    fn a_named_mic_is_used_and_disabled_is_none() {
        let named = Config::parse(
            "[display]\nwidth = 1\nheight = 1\nfps = 1\n[mic]\nalsa_device = \"plughw:CARD=Loopback,DEV=1\"\n",
        )
        .unwrap();
        assert_eq!(
            named.mic.device(),
            Some(MicDevice::Named("plughw:CARD=Loopback,DEV=1".into()))
        );
        let off =
            Config::parse("[display]\nwidth = 1\nheight = 1\nfps = 1\n[mic]\nenabled = false\n")
                .unwrap();
        assert_eq!(off.mic.device(), None);
    }

    #[test]
    fn a_bad_config_is_an_error_not_a_panic() {
        assert!(Config::parse("[display]\nwidth = \"wide\"\n").is_err());
    }
}
