# owon-oscilloscope-mcp

Cross-platform Rust **MCP (Model Context Protocol) server**, **CLI**, and **`SPB*` waveform parser** for **PeakTech 1195 / 1205** and **OWON** oscilloscopes (`HDS1022M`, `HDS1022MN`, `PDS5022S`, `HDS2062M`, etc.).

Built with `#![forbid(unsafe_code)]` using pure-Rust `nusb` (IOKit on macOS, usbfs on Linux, WinUSB on Windows) — **no Windows VM, no `libusb`, and no kernel driver installation required on macOS**.

## Features
- **MCP Stdio Server (`owon-mcp`)**:
  - `scope_list_devices` — Detect connected USB oscilloscopes (`VID 0x5345`, `PID 0x1234`) and RS-232 serial ports.
  - `scope_parse_bin` — Parse offline `SPB*` `.bin` captures (model info, embedded `MUL` DMM readings, `CH1`/`CH2` stats in `mV`, optional samples & `.csv` export).
  - `scope_capture_waveform` — Live USB capture (`STARTBIN` or `STARTMEMDEPTH`) with optional `.bin` / `.csv` output.
  - `scope_capture_screenshot` — Live USB `.bmp` screenshot (`STARTBMP`).
  - `scope_receive_serial` — RS-232 YModem (CRC-16, `115200 8N1`) capture receiver.
- **CLI (`owon-cli`)**:
  - `owon-cli devices`
  - `owon-cli parse <file.bin> [--csv out.csv]`
  - `owon-cli capture [--deep-memory] [--bin out.bin] [--csv out.csv]`
  - `owon-cli screenshot <out.bmp>`

---

## MacBook Setup Guide (Apple Silicon & Intel)

### 1. Install Rust (if not already installed)
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

### 2. Clone & Install `owon-mcp` and `owon-cli`
```bash
git clone https://github.com/IHaveArmss/OWON-Oscilloscope-Software-mcp.git
cd OWON-Oscilloscope-Software-mcp
cargo install --path .
```
This installs `owon-mcp` and `owon-cli` into `~/.cargo/bin/` (make sure `~/.cargo/bin` is on your `PATH`).

### 3. Prepare the Oscilloscope (PeakTech 1195 / 1205)
1. Connect the oscilloscope to your MacBook via USB (use a USB-C to USB-A/Mini-B adapter/cable).
2. On the oscilloscope, configure data transfer mode:
   - Press `MENU` -> `DISP SET` -> `Carry`:
     - Select **`Vectors`** to capture `.bin` waveform data (`scope_capture_waveform`).
     - Select **`Bitmap`** if you want `.bmp` screenshots (`scope_capture_screenshot`).
3. Verify macOS sees the scope:
   ```bash
   owon-cli devices
   ```
   You should see `vendor_id: 21317` (`0x5345`) and `product_id: 4660` (`0x1234`) under `usb_oscilloscopes`.

### 4. Quick CLI Test on MacBook
```bash
# Capture a live waveform and export CSV
owon-cli capture --bin capture.bin --csv capture.csv

# Capture a screenshot
owon-cli screenshot screen.bmp

# Parse an existing .bin file
owon-cli parse capture.bin
```

### 5. Connect `owon-mcp` to Your AI Client on MacBook
Add the following to your MCP client configuration (use the full path from `which owon-mcp`, e.g. `/Users/<you>/.cargo/bin/owon-mcp`):

#### Claude Desktop (`~/Library/Application Support/Claude/claude_desktop_config.json`)
```json
{
  "mcpServers": {
    "owon-oscilloscope": {
      "command": "/Users/YOUR_USERNAME/.cargo/bin/owon-mcp"
    }
  }
}
```

#### Cursor / Antigravity (`mcp_config.json`)
```json
{
  "mcpServers": {
    "owon-oscilloscope": {
      "command": "/Users/YOUR_USERNAME/.cargo/bin/owon-mcp"
    }
  }
}
```

### 6. Troubleshooting on MacBook
- **USB device not found**: Make sure the scope is powered on and not in USB Mass Storage mode; check `system_profiler SPUSBDataType | grep -i 5345` or `owon-cli devices`.
- **RS-232 instead of USB**: If using a USB-to-Serial adapter, pass the `/dev/cu.usbserial-*` port path to `scope_receive_serial` (`115200 8N1` YModem).
- **Empty or unexpected `.bin` payload**: Confirm `[DISP SET] -> [Carry] -> [Vectors]` is selected on the scope before calling `scope_capture_waveform`.

---

## Protocol Summary
- **USB**: `VID 0x5345`, `PID 0x1234`, Configuration `1`, Interface `0`, Bulk OUT `0x03`, Bulk IN `0x81`. Commands: `STARTBIN`, `STARTBMP`, `STARTMEMDEPTH`. Response: 12-byte little-endian header (`payload_len`, `reserved`, `flag`) followed by payload.
- **RS-232**: `115200 8N1`, YModem CRC-16.
- **`.bin` Format**: `SPB<model>` magic + `i32` LE size + optional `MUL` DMM block + `CH1`/`CH2` blocks with 16-bit LE signed ADC samples (`mV = sample * voltage_per_point_mv * 10^atten`).
