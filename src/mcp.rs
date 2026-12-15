//! Stdio Model Context Protocol (MCP) JSON-RPC 2.0 server for OWON / PeakTech oscilloscopes.

use crate::parser::{parse_spb, WaveformCapture};
use crate::protocol::CaptureCommand;
use crate::serial::{list_serial_ports, receive_ymodem};
use crate::usb::{capture_usb, list_oscilloscopes};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
}

fn ok_response(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

fn err_response(id: Value, code: i32, message: impl Into<String>) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message: message.into(),
        }),
    }
}

fn tool_text(text: String, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    })
}

fn capture_summary_json(cap: &WaveformCapture, include_samples: bool) -> Value {
    let channels: Vec<Value> = cap
        .channels
        .iter()
        .map(|ch| {
            let mut obj = json!({
                "name": ch.name,
                "sample_count": ch.sample_count,
                "full_screen_samples": ch.full_screen_samples,
                "timebase_index": ch.timebase_index,
                "voltbase_index": ch.voltbase_index,
                "attenuation_factor": ch.attenuation_factor,
                "time_interval_us": ch.time_interval_us,
                "frequency_hz": ch.frequency_hz,
                "period_us": ch.period_us,
                "voltage_per_point_mv": ch.voltage_per_point_mv,
                "stats": ch.stats,
            });
            if include_samples {
                if let Some(map) = obj.as_object_mut() {
                    map.insert("samples_mv".to_string(), json!(ch.samples_mv));
                }
            }
            obj
        })
        .collect();

    json!({
        "header": cap.header,
        "model": cap.model,
        "declared_size": cap.declared_size,
        "multimeter": cap.multimeter,
        "channels": channels
    })
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "scope_list_devices",
                "description": "List connected PeakTech 1195/1205 / OWON USB oscilloscopes (VID 0x5345, PID 0x1234) and available RS-232 serial ports.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "scope_parse_bin",
                "description": "Parse an offline OWON/PeakTech SPB* .bin waveform capture, returning model info, embedded DMM reading, channel stats (mV), and optional CSV export.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Absolute or relative path to the .bin file" },
                        "include_samples": { "type": "boolean", "description": "Include full samples_mv arrays in JSON output (default false)" },
                        "csv_out": { "type": "string", "description": "Optional path to write CSV waveform data" }
                    },
                    "required": ["path"],
                    "additionalProperties": false
                }
            },
            {
                "name": "scope_capture_waveform",
                "description": "Capture a live waveform from the connected USB oscilloscope (STARTBIN or STARTMEMDEPTH), parse SPB* data, and optionally save .bin and/or .csv.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "deep_memory": { "type": "boolean", "description": "Use STARTMEMDEPTH instead of STARTBIN (default false)" },
                        "include_samples": { "type": "boolean", "description": "Include full samples_mv arrays in JSON output (default false)" },
                        "bin_out": { "type": "string", "description": "Optional path to save raw .bin capture" },
                        "csv_out": { "type": "string", "description": "Optional path to save exported .csv" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "scope_capture_screenshot",
                "description": "Capture a live .bmp screenshot from the connected USB oscilloscope (STARTBMP) and save it to disk.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "output_path": { "type": "string", "description": "Destination file path for the .bmp screenshot" }
                    },
                    "required": ["output_path"],
                    "additionalProperties": false
                }
            },
            {
                "name": "scope_receive_serial",
                "description": "Receive a .bin or .bmp capture over RS-232 YModem (115200 8N1) from the specified serial port.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "port": { "type": "string", "description": "Serial port path (e.g. /dev/cu.usbserial-0001 or /dev/ttyUSB0)" },
                        "timeout_secs": { "type": "integer", "description": "Read timeout in seconds (default 15)" },
                        "output_path": { "type": "string", "description": "Optional path to save received file" },
                        "include_samples": { "type": "boolean", "description": "If SPB* .bin, include full samples_mv arrays (default false)" }
                    },
                    "required": ["port"],
                    "additionalProperties": false
                }
            }
        ]
    })
}

async fn handle_tool_call(name: &str, args: &Value) -> Value {
    match name {
        "scope_list_devices" => {
            let usb = list_oscilloscopes().map_err(|e| e.to_string());
            let serial = list_serial_ports().map_err(|e| e.to_string());
            let payload = json!({
                "usb_oscilloscopes": usb,
                "serial_ports": serial,
            });
            match serde_json::to_string_pretty(&payload) {
                Ok(s) => tool_text(s, false),
                Err(e) => tool_text(e.to_string(), true),
            }
        }
        "scope_parse_bin" => {
            let Some(path) = args.get("path").and_then(Value::as_str) else {
                return tool_text("missing required parameter 'path'".to_string(), true);
            };
            let include_samples = args
                .get("include_samples")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let bytes = match std::fs::read(path) {
                Ok(b) => b,
                Err(e) => return tool_text(format!("failed to read '{path}': {e}"), true),
            };
            let cap = match parse_spb(&bytes) {
                Ok(c) => c,
                Err(e) => return tool_text(format!("failed to parse '{path}': {e}"), true),
            };
            if let Some(csv_path) = args.get("csv_out").and_then(Value::as_str) {
                if let Err(e) = std::fs::write(csv_path, cap.to_csv()) {
                    return tool_text(format!("failed to write CSV '{csv_path}': {e}"), true);
                }
            }
            match serde_json::to_string_pretty(&capture_summary_json(&cap, include_samples)) {
                Ok(s) => tool_text(s, false),
                Err(e) => tool_text(e.to_string(), true),
            }
        }
        "scope_capture_waveform" => {
            let deep = args
                .get("deep_memory")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let include_samples = args
                .get("include_samples")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cmd = if deep {
                CaptureCommand::StartMemDepth
            } else {
                CaptureCommand::StartBin
            };
            let res = match capture_usb(cmd).await {
                Ok(r) => r,
                Err(e) => return tool_text(format!("USB capture failed: {e}"), true),
            };
            if let Some(bin_path) = args.get("bin_out").and_then(Value::as_str) {
                if let Err(e) = std::fs::write(bin_path, &res.payload) {
                    return tool_text(format!("failed to write BIN '{bin_path}': {e}"), true);
                }
            }
            let cap = match parse_spb(&res.payload) {
                Ok(c) => c,
                Err(e) => return tool_text(format!("failed to parse captured data: {e}"), true),
            };
            if let Some(csv_path) = args.get("csv_out").and_then(Value::as_str) {
                if let Err(e) = std::fs::write(csv_path, cap.to_csv()) {
                    return tool_text(format!("failed to write CSV '{csv_path}': {e}"), true);
                }
            }
            match serde_json::to_string_pretty(&capture_summary_json(&cap, include_samples)) {
                Ok(s) => tool_text(s, false),
                Err(e) => tool_text(e.to_string(), true),
            }
        }
        "scope_capture_screenshot" => {
            let Some(out_path) = args.get("output_path").and_then(Value::as_str) else {
                return tool_text("missing required parameter 'output_path'".to_string(), true);
            };
            let res = match capture_usb(CaptureCommand::StartBmp).await {
                Ok(r) => r,
                Err(e) => return tool_text(format!("USB screenshot failed: {e}"), true),
            };
            if let Err(e) = std::fs::write(out_path, &res.payload) {
                return tool_text(format!("failed to write BMP '{out_path}': {e}"), true);
            }
            let summary = json!({
                "output_path": PathBuf::from(out_path),
                "bytes": res.payload.len(),
            });
            match serde_json::to_string_pretty(&summary) {
                Ok(s) => tool_text(s, false),
                Err(e) => tool_text(e.to_string(), true),
            }
        }
        "scope_receive_serial" => {
            let Some(port) = args.get("port").and_then(Value::as_str) else {
                return tool_text("missing required parameter 'port'".to_string(), true);
            };
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(15);
            let include_samples = args
                .get("include_samples")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let port_owned = port.to_string();
            let res = match tokio::task::spawn_blocking(move || {
                receive_ymodem(&port_owned, timeout_secs)
            })
            .await
            {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => return tool_text(format!("serial YModem failed: {e}"), true),
                Err(e) => return tool_text(format!("serial task join error: {e}"), true),
            };

            if let Some(out_path) = args.get("output_path").and_then(Value::as_str) {
                if let Err(e) = std::fs::write(out_path, &res.payload) {
                    return tool_text(format!("failed to write '{out_path}': {e}"), true);
                }
            }

            let parsed = parse_spb(&res.payload)
                .ok()
                .map(|c| capture_summary_json(&c, include_samples));
            let summary = json!({
                "filename": res.filename,
                "bytes": res.payload.len(),
                "waveform": parsed,
            });
            match serde_json::to_string_pretty(&summary) {
                Ok(s) => tool_text(s, false),
                Err(e) => tool_text(e.to_string(), true),
            }
        }
        other => tool_text(format!("unknown tool '{other}'"), true),
    }
}

/// Runs the MCP JSON-RPC 2.0 server over stdin/stdout until EOF.
pub async fn run_stdio_server() -> anyhow::Result<()> {
    let stdin = BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();
    let mut lines = stdin.lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let resp = err_response(Value::Null, -32700, format!("parse error: {e}"));
                let out = serde_json::to_string(&resp)?;
                stdout.write_all(out.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
                continue;
            }
        };

        let Some(id) = req.id else {
            // Notification (e.g., notifications/initialized) — no response expected.
            continue;
        };

        let resp = match req.method.as_str() {
            "initialize" => ok_response(
                id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "owon-oscilloscope-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            ),
            "ping" => ok_response(id, json!({})),
            "tools/list" => ok_response(id, tool_definitions()),
            "tools/call" => {
                let tool_name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = req.params.get("arguments").cloned().unwrap_or(json!({}));
                ok_response(id, handle_tool_call(tool_name, &args).await)
            }
            other => err_response(id, -32601, format!("method not found: {other}")),
        };

        let out = serde_json::to_string(&resp)?;
        stdout.write_all(out.as_bytes()).await?;
        stdout.write_all(b"\n").await?;
        stdout.flush().await?;
    }

    Ok(())
}
