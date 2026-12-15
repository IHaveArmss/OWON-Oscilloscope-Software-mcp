#![forbid(unsafe_code)]
//! Cross-platform Rust library, CLI, and MCP server for PeakTech 1195/1205 & OWON oscilloscopes.

pub mod mcp;
pub mod parser;
pub mod protocol;
pub mod serial;
pub mod usb;
