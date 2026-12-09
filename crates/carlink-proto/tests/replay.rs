//! Feeds byte streams through FrameParser and Message the way carlink-usb does, so the read
//! path is tested on any machine. Hand made streams run always; captures saved by
//! `carlink-dump --capture` into fixtures/ run when present.

use carlink_proto::{CarPlay, FrameParser, Header, Message, MessageType, Open, Plugged};

fn frame(code: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Header::new(MessageType::from(code), payload.len() as u32)
        .encode()
        .to_vec();
    out.extend_from_slice(payload);
    out
}

/// What a boot might look like from the dongle's side: version, Open echo, an unknown type,
/// phone plugged, a video frame and a heartbeat sized nothing.
fn session() -> Vec<u8> {
    let mut version = b"2025.02.25.1521CAY".to_vec();
    version.resize(32, 0);
    let mut open = Vec::new();
    for v in [1024u32, 600, 30, 5, 49152, 2, 2] {
        open.extend_from_slice(&v.to_le_bytes());
    }
    let mut video = Vec::new();
    for v in [1024u32, 600, 0, 0, 0] {
        video.extend_from_slice(&v.to_le_bytes());
    }
    video.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1f]);

    let mut s = frame(204, &version);
    s.extend(frame(1, &open));
    s.extend(frame(42, b"{\"MediaSongName\":\"x\"}"));
    s.extend(frame(2, &3u32.to_le_bytes()));
    s.extend(frame(6, &video));
    s.extend(frame(170, &[]));
    s
}

fn replay(stream: &[u8], chunk: usize) -> Vec<Message> {
    let mut parser = FrameParser::new();
    let mut out = Vec::new();
    for piece in stream.chunks(chunk) {
        parser.push(piece);
        while let Some(frame) = parser.next_frame() {
            let frame = frame.expect("hand made stream has no bad frames");
            out.push(Message::from_frame(
                frame.header.msg_type.into(),
                frame.payload,
            ));
        }
    }
    assert_eq!(parser.buffered(), 0, "leftover bytes with chunk {chunk}");
    out
}

#[test]
fn same_messages_whatever_the_read_size() {
    let stream = session();
    let whole = replay(&stream, stream.len());
    assert_eq!(whole.len(), 6);
    // 1 splits every header, 7 and 16 split headers and payloads at odd places,
    // 64 puts two messages in one read.
    for chunk in [1, 7, 16, 17, 64, 512] {
        assert_eq!(replay(&stream, chunk), whole, "chunk {chunk}");
    }
}

#[test]
fn session_decodes_to_the_expected_types() {
    let msgs = replay(&session(), 13);
    match &msgs[0] {
        Message::SoftwareVersion(v) => assert_eq!(v.version(), "2025.02.25.1521CAY"),
        other => panic!("expected version, got {other:?}"),
    }
    assert!(matches!(&msgs[1], Message::Open(o) if o.width == 1024));
    assert!(matches!(&msgs[2], Message::Unknown { msg_type: 42, .. }));
    assert!(matches!(&msgs[3], Message::Plugged(p) if p.phone_type == 3));
    assert!(matches!(&msgs[4], Message::VideoData(v) if v.h264.starts_with(&[0, 0, 0, 1])));
    assert!(matches!(&msgs[5], Message::Heartbeat));
}

#[test]
fn re_encoding_reproduces_the_stream() {
    let stream = session();
    let again: Vec<u8> = replay(&stream, 5)
        .iter()
        .flat_map(Message::encode)
        .collect();
    assert_eq!(again, stream);
}

/// Every `*.bin` capture in fixtures/ must parse with no framing errors and re-encode
/// to the same bytes.
#[test]
fn fixtures_replay_cleanly() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "bin") {
            continue;
        }
        let stream = std::fs::read(&path).expect("read fixture");
        let mut parser = FrameParser::new();
        parser.push(&stream);
        let mut again = Vec::new();
        while let Some(frame) = parser.next_frame() {
            let frame = frame.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            again.extend(Message::from_frame(frame.header.msg_type.into(), frame.payload).encode());
        }
        assert_eq!(parser.buffered(), 0, "{}: trailing bytes", path.display());
        assert_eq!(again, stream, "{}: re-encode differs", path.display());
    }
}

/// A real session from our CCPA (A15W firmware 2026.07.31.1733OHY) with an iPhone on wireless
/// CarPlay, trimmed and redacted (see docs/PROTOCOL.md "Bench findings").
#[test]
fn ccpa_wireless_capture_parses_to_known_fields() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ccpa-a15w-wireless.bin");
    let stream = std::fs::read(path).expect("read fixture");
    let mut parser = FrameParser::new();
    parser.push(&stream);
    let msgs: Vec<Message> = std::iter::from_fn(|| parser.next_frame())
        .map(|f| {
            let f = f.expect("good frame");
            Message::from_frame(f.header.msg_type.into(), f.payload)
        })
        .collect();

    let version = msgs.iter().find_map(|m| match m {
        Message::SoftwareVersion(v) => Some(v.version()),
        _ => None,
    });
    assert_eq!(version.as_deref(), Some("2026.07.31.1733OHY"));

    let open = msgs.iter().find_map(|m| match m {
        Message::Open(o) => Some(*o),
        _ => None,
    });
    assert_eq!(
        open,
        Some(Open::for_panel(1024, 600, 30)),
        "echo of what we sent"
    );

    let plugged = msgs.iter().find_map(|m| match m {
        Message::Plugged(p) => Some(*p),
        _ => None,
    });
    assert_eq!(
        plugged,
        Some(Plugged {
            phone_type: Plugged::CARPLAY,
            wifi: Some(1)
        })
    );

    let video = msgs
        .iter()
        .find_map(|m| match m {
            Message::VideoData(v) => Some(v),
            _ => None,
        })
        .expect("one VideoData");
    assert_eq!((video.width, video.height, video.flags), (1024, 600, 3));
    assert!(
        video.h264.starts_with(&[0, 0, 0, 1, 0x27]),
        "SPS comes in band, first"
    );

    assert!(
        msgs.iter()
            .any(|m| matches!(m, Message::CarPlay(c) if c.0 == CarPlay::WIFI_ENABLE)),
        "the dongle sends 1000 too"
    );
}

fn fixture(name: &str) -> Vec<Message> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name);
    let stream = std::fs::read(path).expect("read fixture");
    let mut parser = FrameParser::new();
    parser.push(&stream);
    std::iter::from_fn(|| parser.next_frame())
        .map(|f| {
            let f = f.expect("good frame");
            Message::from_frame(f.header.msg_type.into(), f.payload)
        })
        .collect()
}

/// Audio control from a session with music, a pause, Siri and a Maps route with spoken
/// prompts (docs/PROTOCOL.md "Audio streams"). PCM samples are zeroed in the fixture.
#[test]
fn ccpa_audio_capture_classifies_every_message() {
    use carlink_proto::{AudioCommand as C, AudioData, AudioKind};
    let audio: Vec<AudioData> = fixture("ccpa-a15w-audio.bin")
        .into_iter()
        .map(|m| match m {
            Message::AudioData(a) => a,
            other => panic!("only AudioData in this fixture, got {other:?}"),
        })
        .collect();
    assert_eq!(audio.len(), 47);

    // The session opens with media start then output start on the main stream.
    assert_eq!(audio[0].audio_type, AudioData::MAIN);
    assert_eq!(audio[0].kind(), AudioKind::Command(C::MEDIA_START));
    assert_eq!(audio[1].kind(), AudioKind::Command(C::OUTPUT_START));

    let pcm: Vec<(u32, u32, usize)> = audio
        .iter()
        .filter_map(|a| match a.kind() {
            AudioKind::Pcm(p) => Some((a.decode_type, a.audio_type, p.len())),
            _ => None,
        })
        .collect();
    assert_eq!(
        pcm,
        [
            (2, AudioData::MAIN, 11520), // music
            (5, AudioData::MAIN, 960),   // Siri's voice
            (2, AudioData::NAV, 11520),  // a turn prompt
        ]
    );

    // Ducking: every volume change is on the main stream, down to 0.2 or back to 1.0, over 0.5 s.
    let ramps: Vec<(u32, f32, f32)> = audio
        .iter()
        .filter_map(|a| match a.kind() {
            AudioKind::Volume { level, ramp_s } => Some((a.audio_type, level, ramp_s)),
            _ => None,
        })
        .collect();
    assert_eq!(ramps.len(), 6);
    for (stream, level, ramp_s) in ramps {
        assert_eq!(stream, AudioData::MAIN);
        assert!(level == 1.0 || (level - 0.2).abs() < 1e-6, "level {level}");
        assert_eq!(ramp_s, 0.5);
    }

    // Each nav prompt is bracketed by nav start and nav stop on the nav stream.
    let nav: Vec<u8> = audio
        .iter()
        .filter(|a| a.audio_type == AudioData::NAV)
        .filter_map(|a| match a.kind() {
            AudioKind::Command(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(nav.iter().filter(|&&c| c == C::NAV_START).count(), 3);
    assert_eq!(nav.iter().filter(|&&c| c == C::NAV_STOP).count(), 3);
    assert!(
        audio
            .iter()
            .any(|a| a.kind() == AudioKind::Command(C::SIRI_START))
    );
}
