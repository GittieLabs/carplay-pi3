//! The running connection: a reader thread, a writer thread fed by a channel, and a heartbeat.
//! It talks to the endpoints through `ReadHalf` and `WriteHalf`, so the same threads run
//! against nusb on the Pi and against fakes in the tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use carlink_proto::{FrameParser, HEADER_LEN, Message, ProtoError};

use crate::{BootConfig, UsbError};

/// pycarplay and node-carplay both send one every 2 seconds.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(2);
/// How often blocked threads wake up to check for shutdown.
const TICK: Duration = Duration::from_millis(100);
/// Consecutive non-disconnect errors on one endpoint before we give up on the dongle.
const MAX_ERRORS: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// The device went away. Nothing more will work until it's opened again.
    Disconnected,
    /// Anything else: a stall, a timeout, an OS error.
    Other(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disconnected => write!(f, "device disconnected"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

/// The bulk IN side. Returns whatever bytes one read produced, or `None` on timeout.
pub trait ReadHalf: Send + 'static {
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, LinkError>;
}

/// The bulk OUT side. One call is one bulk transfer.
pub trait WriteHalf: Send + 'static {
    fn write(&mut self, bytes: &[u8]) -> Result<(), LinkError>;
}

#[derive(Debug)]
pub enum Event {
    Message(Message),
    /// Bytes that didn't frame. The parser has already skipped to the next good header.
    FrameError(ProtoError),
    /// The dongle is gone or unusable. Sent once; every thread stops after it.
    Disconnected(String),
}

/// Handle to a running dongle. Dropping it stops and joins every thread.
pub struct Dongle {
    tx: Sender<Message>,
    events: Receiver<Event>,
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

struct Shared {
    stop: AtomicBool,
    events: Sender<Event>,
}

impl Shared {
    fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
    }

    /// Stop every thread and report why, only the first time.
    fn disconnect(&self, why: String) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            tracing::warn!(%why, "dongle disconnected");
            let _ = self.events.send(Event::Disconnected(why));
        }
    }
}

impl Dongle {
    /// Start the threads, queue the boot sequence, then start the heartbeat. The connect
    /// messages go out from the heartbeat thread once `boot.connect_delay` has passed.
    pub fn start_with(
        reader: impl ReadHalf,
        writer: impl WriteHalf,
        boot: &BootConfig,
        heartbeat: Duration,
    ) -> Result<Self, UsbError> {
        let boot_msgs = boot.messages()?;
        let later = (boot.connect_delay, boot.connect_messages());
        let (tx, rx) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            events: events_tx,
        });

        let mut threads = Vec::new();
        threads.push(spawn("carlink-read", {
            let shared = shared.clone();
            move || read_loop(reader, &shared)
        })?);
        threads.push(spawn("carlink-write", {
            let shared = shared.clone();
            move || write_loop(writer, rx, &shared)
        })?);

        let mut dongle = Self {
            tx,
            events,
            shared,
            threads,
        };
        for msg in boot_msgs {
            dongle.send(msg)?;
        }
        let hb = spawn("carlink-heartbeat", {
            let shared = dongle.shared.clone();
            let tx = dongle.tx.clone();
            move || heartbeat_loop(tx, heartbeat, later, &shared)
        })?;
        dongle.threads.push(hb);
        Ok(dongle)
    }

    /// Queue a message for the writer thread.
    pub fn send(&self, msg: Message) -> Result<(), UsbError> {
        send_if_running(&self.shared, &self.tx, msg)
    }

    /// A handle another thread can send with, such as a touch reader. `Dongle` itself can't
    /// be shared because it owns the event receiver.
    pub fn sender(&self) -> MessageSender {
        MessageSender {
            tx: self.tx.clone(),
            shared: self.shared.clone(),
        }
    }

    /// Everything the dongle says, in order, plus errors and the final `Disconnected`.
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// False once the dongle disconnected or failed.
    pub fn is_running(&self) -> bool {
        self.shared.running()
    }
}

/// Sends to the dongle from any thread. Fails with `UsbError::Closed` once the dongle is gone.
#[derive(Clone)]
pub struct MessageSender {
    tx: Sender<Message>,
    shared: Arc<Shared>,
}

impl MessageSender {
    pub fn send(&self, msg: Message) -> Result<(), UsbError> {
        send_if_running(&self.shared, &self.tx, msg)
    }
}

fn send_if_running(shared: &Shared, tx: &Sender<Message>, msg: Message) -> Result<(), UsbError> {
    if !shared.running() {
        return Err(UsbError::Closed);
    }
    tx.send(msg).map_err(|_| UsbError::Closed)
}

impl Drop for Dongle {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, UsbError> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .map_err(|e| UsbError::Thread(e.to_string()))
}

fn read_loop(mut reader: impl ReadHalf, shared: &Shared) {
    let mut parser = FrameParser::new();
    let mut errors = 0;
    while shared.running() {
        let bytes = match reader.read(TICK) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(LinkError::Disconnected) => {
                return shared.disconnect("bulk IN: device disconnected".into());
            }
            Err(e) => {
                errors += 1;
                tracing::warn!(error = %e, errors, "bulk IN read failed");
                if errors >= MAX_ERRORS {
                    return shared.disconnect(format!("bulk IN: {e}"));
                }
                continue;
            }
        };
        errors = 0;
        parser.push(&bytes);
        while let Some(frame) = parser.next_frame() {
            let event = match frame {
                Ok(f) => Event::Message(Message::from_frame(f.header.msg_type.into(), f.payload)),
                Err(e) => {
                    tracing::warn!(error = %e, "bad frame from dongle, resyncing");
                    Event::FrameError(e)
                }
            };
            if shared.events.send(event).is_err() {
                return; // nobody is listening; the handle is being dropped
            }
        }
    }
}

fn write_loop(mut writer: impl WriteHalf, rx: Receiver<Message>, shared: &Shared) {
    let mut errors = 0;
    while shared.running() {
        let msg = match rx.recv_timeout(TICK) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // pycarplay and FastCarPlay write the header and the payload as two transfers.
        let bytes = msg.encode();
        let (header, payload) = bytes.split_at(HEADER_LEN);
        let result = writer
            .write(header)
            .and_then(|()| match payload.is_empty() {
                true => Ok(()),
                false => writer.write(payload),
            });
        match result {
            Ok(()) => errors = 0,
            Err(LinkError::Disconnected) => {
                return shared.disconnect("bulk OUT: device disconnected".into());
            }
            Err(e) => {
                errors += 1;
                tracing::warn!(error = %e, errors, msg_type = ?msg.msg_type(), "bulk OUT write failed");
                if errors >= MAX_ERRORS {
                    return shared.disconnect(format!("bulk OUT: {e}"));
                }
            }
        }
    }
}

/// Sends a heartbeat every `every`, and the `later` messages once, after their delay.
fn heartbeat_loop(
    tx: Sender<Message>,
    every: Duration,
    later: (Duration, Vec<Message>),
    shared: &Shared,
) {
    let (delay, mut pending) = later;
    let started = std::time::Instant::now();
    let mut waited = Duration::ZERO;
    while shared.running() {
        let step = TICK.min(every);
        std::thread::sleep(step);
        waited += step;
        if !pending.is_empty() && started.elapsed() >= delay {
            for msg in pending.drain(..) {
                if tx.send(msg).is_err() {
                    return;
                }
            }
        }
        if waited >= every {
            waited = Duration::ZERO;
            if tx.send(Message::Heartbeat).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use carlink_proto::{Header, MessageType};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::{Duration, Instant};

    /// Hands the reader thread whatever the test feeds it. Dropping the sender looks like the
    /// dongle being unplugged.
    struct FakeIn(Receiver<Vec<u8>>);
    impl ReadHalf for FakeIn {
        fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, LinkError> {
            match self.0.recv_timeout(timeout) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(_) => Err(LinkError::Disconnected),
            }
        }
    }

    /// Records every bulk OUT transfer, or fails them all once `fail` is set.
    struct FakeOut(Sender<Vec<u8>>, bool);
    impl WriteHalf for FakeOut {
        fn write(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
            if self.1 {
                return Err(LinkError::Disconnected);
            }
            self.0
                .send(bytes.to_vec())
                .map_err(|_| LinkError::Disconnected)
        }
    }

    fn frame(code: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Header::new(MessageType::from(code), payload.len() as u32)
            .encode()
            .to_vec();
        out.extend_from_slice(payload);
        out
    }

    fn start(
        heartbeat: Duration,
        fail_writes: bool,
    ) -> (Dongle, Sender<Vec<u8>>, Receiver<Vec<u8>>) {
        let (feed, rx_in) = channel();
        let (tx_out, written) = channel();
        let boot = BootConfig::for_panel(1024, 600, 30);
        let dongle = Dongle::start_with(
            FakeIn(rx_in),
            FakeOut(tx_out, fail_writes),
            &boot,
            heartbeat,
        )
        .unwrap();
        (dongle, feed, written)
    }

    fn next_event(d: &Dongle) -> Event {
        d.events()
            .recv_timeout(Duration::from_secs(2))
            .expect("an event within 2 s")
    }

    #[test]
    fn boot_goes_out_as_header_then_payload_transfers() {
        let (_dongle, _feed, written) = start(Duration::from_secs(60), false);
        let want: Vec<Vec<u8>> = BootConfig::for_panel(1024, 600, 30)
            .messages()
            .unwrap()
            .iter()
            .flat_map(|m| {
                let bytes = m.encode();
                let (h, p) = bytes.split_at(16);
                [h.to_vec(), p.to_vec()]
            })
            .collect();
        let got: Vec<Vec<u8>> = (0..want.len())
            .map(|_| written.recv_timeout(Duration::from_secs(2)).unwrap())
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn heartbeat_follows_the_boot_sequence() {
        let (_dongle, _feed, written) = start(Duration::from_millis(20), false);
        let boot_transfers = 2 * BootConfig::for_panel(1024, 600, 30)
            .messages()
            .unwrap()
            .len();
        for _ in 0..boot_transfers {
            written.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        let hb = written.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            hb,
            Message::Heartbeat.encode(),
            "heartbeat is a bare header"
        );
        let again = written.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(again, hb, "and it keeps coming");
    }

    #[test]
    fn connect_messages_go_out_after_the_delay() {
        let (feed_tx, rx_in) = channel::<Vec<u8>>();
        let (tx_out, written) = channel();
        let mut boot = BootConfig::for_panel(1024, 600, 30);
        boot.connect_delay = Duration::from_millis(300);
        let started = Instant::now();
        let _dongle = Dongle::start_with(
            FakeIn(rx_in),
            FakeOut(tx_out, false),
            &boot,
            Duration::from_secs(60),
        )
        .unwrap();
        for _ in 0..2 * boot.messages().unwrap().len() {
            written.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        let connect = boot.connect_messages()[0].encode();
        assert_eq!(
            written.recv_timeout(Duration::from_secs(2)).unwrap(),
            connect[..16]
        );
        assert_eq!(
            written.recv_timeout(Duration::from_secs(2)).unwrap(),
            connect[16..]
        );
        assert!(started.elapsed() >= Duration::from_millis(300));
        drop(feed_tx);
    }

    #[test]
    fn send_queues_after_boot() {
        let (dongle, _feed, written) = start(Duration::from_secs(60), false);
        dongle.send(Message::Unplugged).unwrap();
        let all: Vec<Vec<u8>> =
            std::iter::from_fn(|| written.recv_timeout(Duration::from_millis(500)).ok()).collect();
        assert_eq!(all.last().unwrap(), &Message::Unplugged.encode());
    }

    #[test]
    fn a_sender_works_from_another_thread() {
        let (dongle, _feed, written) = start(Duration::from_secs(60), false);
        let sender = dongle.sender();
        std::thread::spawn(move || sender.send(Message::Unplugged))
            .join()
            .unwrap()
            .unwrap();
        let all: Vec<Vec<u8>> =
            std::iter::from_fn(|| written.recv_timeout(Duration::from_millis(500)).ok()).collect();
        assert_eq!(all.last().unwrap(), &Message::Unplugged.encode());
    }

    #[test]
    fn a_sender_errors_once_the_dongle_is_gone() {
        let (dongle, feed, _written) = start(Duration::from_secs(60), false);
        let sender = dongle.sender();
        drop(feed);
        assert!(matches!(next_event(&dongle), Event::Disconnected(_)));
        assert!(matches!(
            sender.send(Message::Unplugged),
            Err(UsbError::Closed)
        ));
    }

    #[test]
    fn reads_are_reassembled_into_messages() {
        let (dongle, feed, _written) = start(Duration::from_secs(60), false);
        let mut stream = frame(2, &3u32.to_le_bytes());
        stream.extend(frame(4, &[]));
        feed.send(stream[..5].to_vec()).unwrap();
        feed.send(stream[5..].to_vec()).unwrap();
        assert!(
            matches!(next_event(&dongle), Event::Message(Message::Plugged(p)) if p.phone_type == 3)
        );
        assert!(matches!(
            next_event(&dongle),
            Event::Message(Message::Unplugged)
        ));
    }

    #[test]
    fn bad_bytes_are_reported_and_the_stream_continues() {
        let (dongle, feed, _written) = start(Duration::from_secs(60), false);
        let mut stream = vec![0xee; 16];
        stream.extend(frame(4, &[]));
        feed.send(stream).unwrap();
        assert!(matches!(next_event(&dongle), Event::FrameError(_)));
        assert!(matches!(
            next_event(&dongle),
            Event::Message(Message::Unplugged)
        ));
    }

    #[test]
    fn unplugging_reports_once_and_stops_cleanly() {
        let (dongle, feed, _written) = start(Duration::from_millis(20), false);
        drop(feed);
        assert!(matches!(next_event(&dongle), Event::Disconnected(_)));
        let deadline = Instant::now() + Duration::from_secs(2);
        while dongle.is_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!dongle.is_running());
        assert!(
            dongle
                .events()
                .recv_timeout(Duration::from_millis(200))
                .is_err(),
            "only one Disconnected"
        );
        drop(dongle); // joins every thread; would hang the test if one were stuck
    }

    #[test]
    fn a_dead_out_endpoint_also_disconnects() {
        let (dongle, _feed, _written) = start(Duration::from_millis(20), true);
        assert!(matches!(next_event(&dongle), Event::Disconnected(_)));
    }
}
