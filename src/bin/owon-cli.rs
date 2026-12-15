#![forbid(unsafe_code)]

use clap::{Parser, Subcommand};
use owon_oscilloscope_mcp::parser::parse_spb;
use owon_oscilloscope_mcp::protocol::CaptureCommand;
use owon_oscilloscope_mcp::serial::list_serial_ports;
use owon_oscilloscope_mcp::usb::{capture_usb, list_oscilloscopes};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "owon-cli",
    about = "CLI for PeakTech 1195/1205 & OWON oscilloscopes"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List connected USB oscilloscopes and serial ports
    Devices,
    /// Parse an offline SPB* .bin file
    Parse {
        /// Path to .bin file
        path: PathBuf,
        /// Optional CSV output path
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    /// Capture a waveform over USB (STARTBIN or STARTMEMDEPTH)
    Capture {
        /// Use deep memory (STARTMEMDEPTH)
        #[arg(long)]
        deep_memory: bool,
        /// Optional raw .bin output path
        #[arg(long)]
        bin: Option<PathBuf>,
        /// Optional CSV output path
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    /// Capture a .bmp screenshot over USB (STARTBMP)
    Screenshot {
        /// Output .bmp path
        output: PathBuf,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Devices => {
            let usb = list_oscilloscopes()?;
            let serial = list_serial_ports()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "usb_oscilloscopes": usb,
                    "serial_ports": serial,
                }))?
            );
        }
        Commands::Parse { path, csv } => {
            let bytes = std::fs::read(&path)?;
            let cap = parse_spb(&bytes)?;
            if let Some(csv_path) = csv {
                std::fs::write(csv_path, cap.to_csv())?;
            }
            println!(
                "{} | {} | {} channels",
                cap.header,
                cap.model.model_name,
                cap.channels.len()
            );
            for ch in &cap.channels {
                println!(
                    "  {}: {} pts | dt={} us | freq={:.2} Hz | Vpp={:.2} mV | Mean={:.2} mV",
                    ch.name,
                    ch.sample_count,
                    ch.time_interval_us,
                    ch.frequency_hz,
                    ch.stats.vpp_mv,
                    ch.stats.mean_mv
                );
            }
        }
        Commands::Capture {
            deep_memory,
            bin,
            csv,
        } => {
            let cmd = if deep_memory {
                CaptureCommand::StartMemDepth
            } else {
                CaptureCommand::StartBin
            };
            let res = capture_usb(cmd).await?;
            if let Some(bin_path) = bin {
                std::fs::write(bin_path, &res.payload)?;
            }
            let cap = parse_spb(&res.payload)?;
            if let Some(csv_path) = csv {
                std::fs::write(csv_path, cap.to_csv())?;
            }
            println!(
                "Captured {} ({} channels, {} bytes)",
                cap.model.model_name,
                cap.channels.len(),
                res.payload.len()
            );
        }
        Commands::Screenshot { output } => {
            let res = capture_usb(CaptureCommand::StartBmp).await?;
            std::fs::write(&output, &res.payload)?;
            println!("Saved {} bytes to {}", res.payload.len(), output.display());
        }
    }
    Ok(())
}
