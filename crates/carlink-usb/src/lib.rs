//! USB transport for Carlinkit dongles: find one, claim its bulk endpoints, send the boot
//! sequence, keep the heartbeat going, and hand back parsed messages.
//!
//! ```no_run
//! use carlink_usb::{BootConfig, Dongle, Event};
//! let (dongle, _info) = Dongle::open(0, &BootConfig::for_panel(1024, 600, 30))?;
//! while let Ok(event) = dongle.events().recv() {
//!     match event {
//!         Event::Message(m) => println!("{:?}", m.msg_type()),
//!         Event::FrameError(e) => eprintln!("{e}"),
//!         Event::Disconnected(why) => break,
//!     }
//! }
//! # Ok::<(), carlink_usb::UsbError>(())
//! ```

mod boot;
mod link;
mod nusb_link;

pub use boot::BootConfig;
pub use link::{Dongle, Event, HEARTBEAT_INTERVAL, LinkError, MessageSender, ReadHalf, WriteHalf};

use nusb::MaybeFuture;

/// Carlinkit / "Magic Communication Tec." vendor ID.
pub const VENDOR_ID: u16 = 0x1314;
/// 0x1520: CPC200-Autokit and the wired CCPM. 0x1521: CPC200-CCPA (Hudiy's productId 5409).
pub const PRODUCT_IDS: [u16; 2] = [0x1520, 0x1521];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DongleInfo {
    pub product_id: u16,
    pub bus: String,
    pub address: u8,
    pub product: Option<String>,
}

impl From<&nusb::DeviceInfo> for DongleInfo {
    fn from(d: &nusb::DeviceInfo) -> Self {
        Self {
            product_id: d.product_id(),
            bus: d.bus_id().to_string(),
            address: d.device_address(),
            product: d.product_string().map(str::to_owned),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UsbError {
    #[error("usb: {0}")]
    Nusb(#[from] nusb::Error),
    #[error("no Carlinkit dongle found (looking for 1314:1520 or 1314:1521)")]
    NotFound,
    #[error("dongle endpoints: {0}")]
    Endpoints(String),
    #[error("boot config: {0}")]
    Proto(#[from] carlink_proto::ProtoError),
    #[error("dongle connection is closed")]
    Closed,
    #[error("could not start thread: {0}")]
    Thread(String),
}

fn is_dongle(d: &nusb::DeviceInfo, only: u16) -> bool {
    d.vendor_id() == VENDOR_ID
        && PRODUCT_IDS.contains(&d.product_id())
        && (only == 0 || d.product_id() == only)
}

/// List every attached Carlinkit dongle. `only` narrows to one product ID (0 means any).
pub fn find_dongles(only: u16) -> Result<Vec<DongleInfo>, UsbError> {
    Ok(nusb::list_devices()
        .wait()?
        .filter(|d| is_dongle(d, only))
        .map(|d| DongleInfo::from(&d))
        .collect())
}
