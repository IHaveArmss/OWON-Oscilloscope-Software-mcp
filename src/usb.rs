//! Cross-platform pure-Rust USB transport (`nusb`) for `VID_5345&PID_1234`.

use crate::protocol::{
    CaptureCommand, UsbFrameHeader, UsbPayloadKind, USB_EP_IN, USB_EP_OUT, USB_INTERFACE, USB_PID,
    USB_TIMEOUT_MS, USB_VID,
};
use nusb::transfer::RequestBuffer;
use serde::Serialize;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Clone, Serialize)]
pub struct UsbDeviceSummary {
    pub bus_number: u8,
    pub device_address: u8,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial_number: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UsbCaptureResult {
    pub kind: UsbPayloadKind,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum UsbError {
    #[error(
        "no OWON / PeakTech USB oscilloscope found (VID 0x{USB_VID:04X}, PID 0x{USB_PID:04X})"
    )]
    DeviceNotFound,
    #[error("USB error: {0}")]
    Nusb(#[from] nusb::Error),
    #[error("USB transfer failed: {0}")]
    Transfer(#[from] nusb::transfer::TransferError),
    #[error("USB operation timed out after {USB_TIMEOUT_MS} ms")]
    Timeout,
    #[error("protocol error: {0}")]
    Protocol(#[from] crate::protocol::ProtocolError),
    #[error("short bulk write: wrote {wrote} of {expected} bytes")]
    ShortWrite { wrote: usize, expected: usize },
}

/// Lists all connected USB devices matching `VID_5345&PID_1234`.
pub fn list_oscilloscopes() -> Result<Vec<UsbDeviceSummary>, UsbError> {
    let devices = nusb::list_devices()?;
    let mut out = Vec::new();
    for dev in devices {
        if dev.vendor_id() == USB_VID && dev.product_id() == USB_PID {
            out.push(UsbDeviceSummary {
                bus_number: dev.bus_number(),
                device_address: dev.device_address(),
                vendor_id: dev.vendor_id(),
                product_id: dev.product_id(),
                manufacturer: dev.manufacturer_string().map(str::to_string),
                product: dev.product_string().map(str::to_string),
                serial_number: dev.serial_number().map(str::to_string),
            });
        }
    }
    Ok(out)
}

async fn read_exact_bulk_in(
    iface: &nusb::Interface,
    len: usize,
    timeout: Duration,
) -> Result<Vec<u8>, UsbError> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let remaining = len - out.len();
        let req_len = remaining.min(16_384);
        let completion = tokio::time::timeout(
            timeout,
            iface.bulk_in(USB_EP_IN, RequestBuffer::new(req_len)),
        )
        .await
        .map_err(|_| UsbError::Timeout)?;
        let data = completion.into_result()?;
        if data.is_empty() {
            break;
        }
        out.extend_from_slice(&data);
    }
    Ok(out)
}

async fn read_frame(
    iface: &nusb::Interface,
    timeout: Duration,
) -> Result<(UsbFrameHeader, Vec<u8>), UsbError> {
    let hdr_bytes = tokio::time::timeout(timeout, iface.bulk_in(USB_EP_IN, RequestBuffer::new(12)))
        .await
        .map_err(|_| UsbError::Timeout)?
        .into_result()?;
    let hdr = UsbFrameHeader::parse(&hdr_bytes)?;
    let payload = read_exact_bulk_in(iface, hdr.payload_len, timeout).await?;
    Ok((hdr, payload))
}

/// Sends a capture command (`STARTBIN`, `STARTBMP`, `STARTMEMDEPTH`) over USB and reads the response.
pub async fn capture_usb(command: CaptureCommand) -> Result<UsbCaptureResult, UsbError> {
    let dev_info = nusb::list_devices()?
        .find(|d| d.vendor_id() == USB_VID && d.product_id() == USB_PID)
        .ok_or(UsbError::DeviceNotFound)?;

    let device = dev_info.open()?;
    let iface = device.claim_interface(USB_INTERFACE)?;
    let timeout = Duration::from_millis(USB_TIMEOUT_MS);

    let cmd_bytes = command.as_bytes().to_vec();
    let expected = cmd_bytes.len();
    let write_comp = tokio::time::timeout(timeout, iface.bulk_out(USB_EP_OUT, cmd_bytes))
        .await
        .map_err(|_| UsbError::Timeout)?;
    let wrote = write_comp.into_result()?.actual_length();
    if wrote != expected {
        return Err(UsbError::ShortWrite { wrote, expected });
    }

    let (first_hdr, mut payload) = read_frame(&iface, timeout).await?;
    let kind = first_hdr.kind;
    if let UsbPayloadKind::MemDepth {
        mut remaining_chunks,
    } = kind
    {
        while remaining_chunks > 0 {
            let (_hdr, chunk) = read_frame(&iface, timeout).await?;
            payload.extend_from_slice(&chunk);
            remaining_chunks -= 1;
        }
    }

    Ok(UsbCaptureResult { kind, payload })
}
