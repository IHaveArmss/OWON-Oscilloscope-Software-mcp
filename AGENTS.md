# AGENTS.md — `owon-oscilloscope-mcp`

## Architecture & Engineering Rules
- **Rust-only, `#![forbid(unsafe_code)]`**, with `unwrap_used = "deny"` and `expect_used = "deny"` in `Cargo.toml`.
- **Cross-platform first**: Uses pure-Rust `nusb` (IOKit on macOS, usbfs on Linux, WinUSB on Windows) and `serialport` with `default-features = false` so there are zero C/system library dependencies (`libusb` / `libudev`) on macOS or Linux.
- **Single-threaded async runtime**: `owon-mcp` and `owon-cli` use `#[tokio::main(flavor = "current_thread")]` with `tokio` features `["io-std", "io-util", "macros", "rt", "time"]`.

## Struggles & Pitfalls Solved During Reverse Engineering & Build
1. **`SPB*` channel block size (`blk_sz`) off-by-4 trap**:
   - In `com.owon.uppersoft.oscilloscope.c.a.b`, `blk_sz` (4 bytes LE) is read *after* recording the stream position `iD2 = aVar.d()`. That means `blk_sz` **includes the 4 bytes of `blk_sz` itself** (`48` header bytes + `sample_count * 2`).
   - Initial byte-offset calculations that added `blk_sz` *after* reading `blk_sz` landed 4 bytes into `CH2` and corrupted the second channel. Verified exact alignment against `D0610251417.bin` (`30113` bytes = `10` + `3+15048` + `3+15048` + `1`), `D0610251521.bin`, and `D0703301114.bin`.
2. **`libudev-sys` build failure on headless Linux**:
   - `serialport = "4.6"` with default features requires `libudev.pc` via `pkg-config` on Linux. Switching to `serialport = { version = "4.6", default-features = false }` eliminated the C dependency while keeping `/dev/cu.*` and `/dev/tty*` enumeration working on macOS and Linux.
3. **`nusb` 0.1 & `tokio` feature mismatches**:
   - `tokio` needed `"time"` enabled for `tokio::time::timeout` in `src/usb.rs` and `flavor = "current_thread"` because `rt-multi-thread` is intentionally omitted.
   - `nusb::transfer::ResponseBuffer` uses `.actual_length()`, not `.actual_len()`.
4. **Clippy `expect_used` in test modules**:
   - Workspace-level `expect_used = "deny"` applies to `--all-targets` (including unit tests). Annotated `#[cfg(test)]` modules with `#[allow(clippy::expect_used)]` while keeping production code strictly `expect`-free.

## Verification Checklist (Run Before Every Push)
```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
