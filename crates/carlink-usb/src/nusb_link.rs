//! The real endpoints, through nusb. Everything here needs a dongle to exercise; the logic
//! that doesn't (endpoint picking) is a plain function with tests.

use std::time::Duration;

use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, In, Out, TransferError};
use nusb::{Endpoint, MaybeFuture};

use crate::link::{HEARTBEAT_INTERVAL, LinkError, ReadHalf, WriteHalf};
use crate::{BootConfig, Dongle, DongleInfo, UsbError, VENDOR_ID, is_dongle};

/// pycarplay, FastCarPlay and node-carplay all use configuration 1, interface 0, alt 0.
const CONFIGURATION: u8 = 1;
const INTERFACE: u8 = 0;
/// Size of each bulk IN transfer. A multiple of any max packet size, and big enough that a
/// video frame takes a few transfers rather than dozens.
const IN_TRANSFER: usize = 64 * 1024;
/// IN transfers kept queued so the dongle never waits on us between reads.
const IN_FLIGHT: usize = 4;
const OUT_TIMEOUT: Duration = Duration::from_secs(1);

/// First bulk IN and first bulk OUT address, from (address, type) pairs off the descriptor.
/// All three reference hosts pick endpoints by direction like this; none hardcodes them.
pub(crate) fn pick_bulk_endpoints(
    endpoints: impl IntoIterator<Item = (u8, TransferType)>,
) -> Option<(u8, u8)> {
    let (mut ep_in, mut ep_out) = (None, None);
    for (address, kind) in endpoints {
        if kind != TransferType::Bulk {
            continue;
        }
        let slot = if address & 0x80 != 0 {
            &mut ep_in
        } else {
            &mut ep_out
        };
        slot.get_or_insert(address);
    }
    Some((ep_in?, ep_out?))
}

fn link_error(e: TransferError) -> LinkError {
    match e {
        TransferError::Disconnected => LinkError::Disconnected,
        other => LinkError::Other(other.to_string()),
    }
}

pub struct UsbIn {
    ep: Endpoint<Bulk, In>,
}

impl UsbIn {
    fn new(mut ep: Endpoint<Bulk, In>) -> Self {
        for _ in 0..IN_FLIGHT {
            let buf = ep.allocate(IN_TRANSFER);
            ep.submit(buf);
        }
        Self { ep }
    }
}

impl ReadHalf for UsbIn {
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        if self.ep.pending() == 0 {
            // Can't happen (every completion is resubmitted), but wait_next_complete
            // panics on an empty queue, so make sure.
            let buf = self.ep.allocate(IN_TRANSFER);
            self.ep.submit(buf);
        }
        let Some(done) = self.ep.wait_next_complete(timeout) else {
            return Ok(None);
        };
        let data = done.buffer.to_vec();
        let mut buf = done.buffer;
        buf.clear();
        self.ep.submit(buf);
        done.status.map_err(link_error)?;
        Ok(Some(data))
    }
}

pub struct UsbOut {
    ep: Endpoint<Bulk, Out>,
}

impl WriteHalf for UsbOut {
    fn write(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        let done = self
            .ep
            .transfer_blocking(Buffer::from(bytes.to_vec()), OUT_TIMEOUT);
        done.status.map_err(link_error)
    }
}

/// Open the first matching dongle and claim its bulk endpoints.
pub fn open_endpoints(only: u16) -> Result<(UsbIn, UsbOut, DongleInfo), UsbError> {
    let found = nusb::list_devices()
        .wait()?
        .find(|d| is_dongle(d, only))
        .ok_or(UsbError::NotFound)?;
    let info = DongleInfo::from(&found);
    let device = found.open().wait()?;

    let configured = device
        .active_configuration()
        .is_ok_and(|c| c.configuration_value() == CONFIGURATION);
    if !configured {
        tracing::debug!("setting configuration {CONFIGURATION}");
        if let Err(e) = device.set_configuration(CONFIGURATION).wait() {
            tracing::warn!(error = %e, "set_configuration failed, trying the active one");
        }
    }
    let config = device
        .active_configuration()
        .map_err(|e| UsbError::Endpoints(e.to_string()))?;
    let alt = config
        .interface_alt_settings()
        .find(|a| a.interface_number() == INTERFACE && a.alternate_setting() == 0)
        .ok_or_else(|| UsbError::Endpoints(format!("no interface {INTERFACE}")))?;
    let (in_addr, out_addr) =
        pick_bulk_endpoints(alt.endpoints().map(|e| (e.address(), e.transfer_type())))
            .ok_or_else(|| UsbError::Endpoints("need one bulk IN and one bulk OUT".into()))?;
    tracing::info!(
        vid = format!("{VENDOR_ID:04x}"),
        pid = format!("{:04x}", info.product_id),
        ep_in = format!("0x{in_addr:02x}"),
        ep_out = format!("0x{out_addr:02x}"),
        "opened dongle"
    );

    let iface = device.detach_and_claim_interface(INTERFACE).wait()?;
    let mut ep_in = iface.endpoint::<Bulk, In>(in_addr)?;
    let mut ep_out = iface.endpoint::<Bulk, Out>(out_addr)?;
    // pycarplay clears halt on both endpoints after finding them.
    for (name, result) in [
        ("in", ep_in.clear_halt().wait()),
        ("out", ep_out.clear_halt().wait()),
    ] {
        if let Err(e) = result {
            tracing::warn!(endpoint = name, error = %e, "clear_halt failed");
        }
    }
    Ok((UsbIn::new(ep_in), UsbOut { ep: ep_out }, info))
}

impl Dongle {
    /// Open the first matching dongle (`only` = 0 for any product ID), send the boot
    /// sequence and start the 2 second heartbeat.
    pub fn open(only: u16, boot: &BootConfig) -> Result<(Self, DongleInfo), UsbError> {
        let (reader, writer, info) = open_endpoints(only)?;
        let dongle = Self::start_with(reader, writer, boot, HEARTBEAT_INTERVAL)?;
        Ok((dongle, info))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nusb::descriptors::TransferType;

    #[test]
    fn picks_the_bulk_pair_by_direction() {
        let eps = [
            (0x83, TransferType::Interrupt),
            (0x81, TransferType::Bulk),
            (0x02, TransferType::Bulk),
        ];
        assert_eq!(pick_bulk_endpoints(eps), Some((0x81, 0x02)));
    }

    #[test]
    fn needs_both_directions() {
        assert_eq!(pick_bulk_endpoints([(0x81, TransferType::Bulk)]), None);
        assert_eq!(pick_bulk_endpoints([]), None);
    }
}
