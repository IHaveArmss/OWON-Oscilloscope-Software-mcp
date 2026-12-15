//! Wire protocol constants and framing for PeakTech 1195/1205 & OWON scopes.

use thiserror::Error;

/// USB Vendor ID (`0x5345` / 21317).
pub const USB_VID: u16 = 0x5345;
/// USB Product ID (`0x1234` / 4660).
pub const USB_PID: u16 = 0x1234;
/// USB Configuration index.
pub const USB_CONFIGURATION: u8 = 1;
/// USB Interface number.
pub const USB_INTERFACE: u8 = 0;
/// Bulk OUT endpoint for ASCII commands.
pub const USB_EP_OUT: u8 = 0x03;
/// Bulk IN endpoint for 12-byte header and payload.
pub const USB_EP_IN: u8 = 0x81;
/// Default USB transfer timeout in milliseconds.
pub const USB_TIMEOUT_MS: u64 = 2000;

/// Fixed RS-232 baud rate.
pub const SERIAL_BAUD_RATE: u32 = 115_200;

/// Commands supported over USB Bulk OUT (`0x03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureCommand {
    /// `STARTBIN` — standard `.bin` waveform capture.
    StartBin,
    /// `STARTBMP` — `.bmp` screen capture.
    StartBmp,
    /// `STARTMEMDEPTH` — deep-memory `.bin` waveform capture.
    StartMemDepth,
}

impl CaptureCommand {
    /// Returns the ASCII command bytes sent to the oscilloscope.
    pub fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::StartBin => b"STARTBIN",
            Self::StartBmp => b"STARTBMP",
            Self::StartMemDepth => b"STARTMEMDEPTH",
        }
    }

    /// Returns the human-readable command name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StartBin => "STARTBIN",
            Self::StartBmp => "STARTBMP",
            Self::StartMemDepth => "STARTMEMDEPTH",
        }
    }
}

/// Decoded payload type from the 12-byte USB response header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsbPayloadKind {
    /// Standard `.bin` (`SPB*`) waveform file (`flag <= 0`).
    Bin,
    /// `.bmp` screenshot (`flag == 1`).
    Bmp,
    /// Multi-chunk deep-memory `.bin` transfer (`flag >= 128`, `chunks = flag - 128 + 1`).
    MemDepth { remaining_chunks: u32 },
}

/// 12-byte little-endian response header read from Bulk IN (`0x81`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbFrameHeader {
    /// Payload byte length (`abs(i32::from_le_bytes([0..4]))`).
    pub payload_len: usize,
    /// Raw 32-bit field at bytes `[4..8]`.
    pub reserved: i32,
    /// Transfer type flag at bytes `[8..12]`.
    pub kind: UsbPayloadKind,
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("invalid USB response header length: expected 12 bytes, got {0}")]
    InvalidHeaderLength(usize),
    #[error("unsupported USB transfer flag: {0}")]
    UnsupportedTransferFlag(i32),
    #[error("USB payload length overflow: {0}")]
    InvalidPayloadLength(i32),
}

impl UsbFrameHeader {
    /// Parses a 12-byte little-endian header from Bulk IN (`0x81`).
    pub fn parse(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 12 {
            return Err(ProtocolError::InvalidHeaderLength(buf.len()));
        }
        let raw_len = i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        let payload_len = usize::try_from(raw_len.unsigned_abs())
            .map_err(|_| ProtocolError::InvalidPayloadLength(raw_len))?;
        let reserved = i32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
        let flag = i32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);

        let kind = if flag == 1 {
            UsbPayloadKind::Bmp
        } else if flag <= 0 {
            UsbPayloadKind::Bin
        } else if flag >= 128 {
            UsbPayloadKind::MemDepth {
                remaining_chunks: (flag - 128) as u32,
            }
        } else {
            return Err(ProtocolError::UnsupportedTransferFlag(flag));
        };

        Ok(Self {
            payload_len,
            reserved,
            kind,
        })
    }
}

/// Computes standard YModem CRC-16 (CCITT `0x1021`, initial value `0`).
pub fn ymodem_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_bin_header() {
        let mut raw = [0u8; 12];
        raw[0..4].copy_from_slice(&30113i32.to_le_bytes());
        raw[8..12].copy_from_slice(&0i32.to_le_bytes());
        let hdr = UsbFrameHeader::parse(&raw).expect("valid bin header");
        assert_eq!(hdr.payload_len, 30113);
        assert_eq!(hdr.kind, UsbPayloadKind::Bin);
    }

    #[test]
    fn parses_bmp_and_memdepth_headers() {
        let mut raw = [0u8; 12];
        raw[0..4].copy_from_slice(&(-153654i32).to_le_bytes());
        raw[8..12].copy_from_slice(&1i32.to_le_bytes());
        let hdr = UsbFrameHeader::parse(&raw).expect("valid bmp header");
        assert_eq!(hdr.payload_len, 153654);
        assert_eq!(hdr.kind, UsbPayloadKind::Bmp);

        raw[8..12].copy_from_slice(&130i32.to_le_bytes());
        let hdr2 = UsbFrameHeader::parse(&raw).expect("valid memdepth header");
        assert_eq!(
            hdr2.kind,
            UsbPayloadKind::MemDepth {
                remaining_chunks: 2
            }
        );
    }

    #[test]
    fn ymodem_crc16_matches_known_vector() {
        assert_eq!(ymodem_crc16(b"123456789"), 0x31C3);
    }
}
