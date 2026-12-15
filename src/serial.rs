//! RS-232 serial YModem receiver (`115200 8N1`) for PeakTech 1195/1205 & OWON scopes.

use crate::protocol::{ymodem_crc16, SERIAL_BAUD_RATE};
use serde::Serialize;
use std::io::{Read, Write};
use std::time::Duration;
use thiserror::Error;

const SOH: u8 = 0x01;
const STX: u8 = 0x02;
const EOT: u8 = 0x04;
const ACK: u8 = 0x06;
const NAK: u8 = 0x15;
const CAN: u8 = 0x18;
const CRC_MODE: u8 = b'C';

#[derive(Debug, Clone, Serialize)]
pub struct SerialPortSummary {
    pub port_name: String,
    pub port_type: String,
}

#[derive(Debug, Clone)]
pub struct SerialCaptureResult {
    pub filename: Option<String>,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum SerialError {
    #[error("serial port error: {0}")]
    Port(#[from] serialport::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("transfer cancelled by oscilloscope (CAN)")]
    Cancelled,
    #[error("YModem protocol error: {0}")]
    Protocol(String),
}

/// Lists available serial ports on this host.
pub fn list_serial_ports() -> Result<Vec<SerialPortSummary>, SerialError> {
    let ports = serialport::available_ports()?;
    Ok(ports
        .into_iter()
        .map(|p| SerialPortSummary {
            port_name: p.port_name,
            port_type: format!("{:?}", p.port_type),
        })
        .collect())
}

/// Receives a single file over YModem (CRC-16) at 115200 8N1.
pub fn receive_ymodem(
    port_name: &str,
    timeout_secs: u64,
) -> Result<SerialCaptureResult, SerialError> {
    let mut port = serialport::new(port_name, SERIAL_BAUD_RATE)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .timeout(Duration::from_secs(timeout_secs))
        .open()?;

    // Initiate YModem-CRC transfer.
    port.write_all(&[CRC_MODE])?;
    port.flush()?;

    let mut expected_block: u8 = 0;
    let mut filename: Option<String> = None;
    let mut declared_len: Option<usize> = None;
    let mut payload = Vec::new();
    let mut saw_eot = false;

    loop {
        let mut head = [0u8; 1];
        port.read_exact(&mut head)?;
        let data_len = match head[0] {
            SOH => 128,
            STX => 1024,
            EOT => {
                port.write_all(&[ACK, CRC_MODE])?;
                port.flush()?;
                saw_eot = true;
                expected_block = 0;
                continue;
            }
            CAN => return Err(SerialError::Cancelled),
            other => {
                return Err(SerialError::Protocol(format!(
                    "unexpected YModem header byte 0x{other:02X}"
                )));
            }
        };

        let mut seq = [0u8; 2];
        port.read_exact(&mut seq)?;
        if seq[0].wrapping_add(seq[1]) != 0xFF {
            port.write_all(&[NAK])?;
            port.flush()?;
            continue;
        }

        let mut block = vec![0u8; data_len + 2];
        port.read_exact(&mut block)?;
        let data = &block[..data_len];
        let recv_crc = u16::from_be_bytes([block[data_len], block[data_len + 1]]);
        if recv_crc != ymodem_crc16(data) {
            port.write_all(&[NAK])?;
            port.flush()?;
            continue;
        }

        if saw_eot && seq[0] == 0 {
            port.write_all(&[ACK])?;
            port.flush()?;
            break;
        }

        if seq[0] != expected_block {
            port.write_all(&[NAK])?;
            port.flush()?;
            continue;
        }

        if expected_block == 0 && filename.is_none() {
            let name_end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            let name = String::from_utf8_lossy(&data[..name_end]).to_string();
            if name.is_empty() {
                port.write_all(&[ACK])?;
                port.flush()?;
                break;
            }
            filename = Some(name);
            let rest = &data[name_end.saturating_add(1)..];
            let size_end = rest
                .iter()
                .position(|&b| b == 0 || b == b' ')
                .unwrap_or(rest.len());
            if let Ok(sz) = std::str::from_utf8(&rest[..size_end])
                .unwrap_or("")
                .parse::<usize>()
            {
                declared_len = Some(sz);
            }
            port.write_all(&[ACK, CRC_MODE])?;
        } else {
            payload.extend_from_slice(data);
            port.write_all(&[ACK])?;
        }
        port.flush()?;
        expected_block = expected_block.wrapping_add(1);
    }

    if let Some(len) = declared_len {
        if payload.len() > len {
            payload.truncate(len);
        }
    }

    Ok(SerialCaptureResult { filename, payload })
}
