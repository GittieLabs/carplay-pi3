//! Finding the microphone. Pure parsing of /proc/asound so it tests anywhere; the GStreamer
//! capture itself is in `mic` (gst feature).

/// The first capture device that isn't the ALSA loopback, as an ALSA name such as
/// "plughw:CARD=Device,DEV=0" (plughw converts to the rate we ask for). `cards` is
/// /proc/asound/cards and `pcm` is /proc/asound/pcm.
pub fn find_capture_device(cards: &str, pcm: &str) -> Option<String> {
    pcm.lines()
        .filter(|l| l.contains("capture"))
        .find_map(|line| {
            let (card, dev) = line.split(':').next()?.trim().split_once('-')?;
            let (card, dev): (u32, u32) = (card.parse().ok()?, dev.parse().ok()?);
            let id = card_id(cards, card)?;
            (id != "Loopback").then(|| format!("plughw:CARD={id},DEV={dev}"))
        })
}

/// The short id in brackets for card number `n`: " 3 [Device   ]: USB-Audio - ..." is "Device".
fn card_id(cards: &str, n: u32) -> Option<&str> {
    cards.lines().find_map(|line| {
        let (num, rest) = line.trim_start().split_once(' ')?;
        if num.parse::<u32>().ok()? != n {
            return None;
        }
        let id = rest
            .trim_start()
            .strip_prefix('[')?
            .split(']')
            .next()?
            .trim();
        (!id.is_empty()).then_some(id)
    })
}

/// Read /proc/asound and find the mic. `None` on any read failure or when there's no mic.
pub fn detect_capture_device() -> Option<String> {
    let cards = std::fs::read_to_string("/proc/asound/cards").ok()?;
    let pcm = std::fs::read_to_string("/proc/asound/pcm").ok()?;
    find_capture_device(&cards, &pcm)
}

#[cfg(test)]
mod tests {
    use super::*;

    // From our Pi 3 on Dec 7, 2026, with snd-aloop loaded.
    const CARDS: &str = " 0 [Headphones     ]: bcm2835_headpho - bcm2835 Headphones
                      bcm2835 Headphones
 1 [vc4hdmi        ]: vc4-hdmi - vc4-hdmi
                      vc4-hdmi
 2 [Loopback       ]: Loopback - Loopback
                      Loopback 1
";
    const PCM: &str = "00-00: bcm2835 Headphones : bcm2835 Headphones : playback 8
01-00: MAI PCM i2s-hifi-0 : MAI PCM i2s-hifi-0 : playback 1
02-00: Loopback PCM : Loopback PCM : playback 8 : capture 8
02-01: Loopback PCM : Loopback PCM : playback 8 : capture 8
";

    #[test]
    fn no_real_mic_means_none_even_with_a_loopback() {
        assert_eq!(find_capture_device(CARDS, PCM), None);
    }

    #[test]
    fn a_usb_mic_is_found_by_card_name() {
        let cards = format!(
            "{CARDS} 3 [Device         ]: USB-Audio - USB PnP Sound Device\n                      C-Media USB PnP Sound Device at usb-3f980000.usb-1.4, full speed\n"
        );
        let pcm = format!("{PCM}03-00: USB Audio : USB Audio : capture 1\n");
        assert_eq!(
            find_capture_device(&cards, &pcm).as_deref(),
            Some("plughw:CARD=Device,DEV=0")
        );
    }

    #[test]
    fn playback_only_cards_are_skipped() {
        let cards = " 0 [Speaker        ]: USB-Audio - Speaker\n";
        let pcm = "00-00: USB Audio : USB Audio : playback 1\n";
        assert_eq!(find_capture_device(cards, pcm), None);
    }

    #[test]
    fn junk_is_none_not_a_panic() {
        assert_eq!(find_capture_device("", ""), None);
        assert_eq!(find_capture_device("garbage", "xx-yy: capture 1"), None);
    }
}
