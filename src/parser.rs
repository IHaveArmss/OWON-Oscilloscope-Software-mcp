//! Parser for OWON / PeakTech `SPB*` binary waveform captures (`.bin`).

use serde::Serialize;
use thiserror::Error;

/// Known OWON / PeakTech model identifiers from the `SPB<model>` header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelInfo {
    pub code: String,
    pub model_name: &'static str,
}

impl ModelInfo {
    pub fn from_header(header: &str) -> Self {
        let code = header.get(3..).unwrap_or("").to_string();
        let model_name = match code.as_str() {
            "V11" => "HDS1022M (PeakTech 1195/1205)",
            "V10" => "HDS1022MN",
            "V12" => "HDS1021M",
            "V01" => "PDS5022S",
            "V02" => "MSO5022S",
            "W11" => "HDS2062M",
            "W10" => "HDS2062MN",
            "W03" => "PDS6062S",
            "W02" => "PDS6062T",
            "W01" | "X02" => "PDS7102T",
            "X01" => "MSO7102",
            "X10" => "HDS3102MN",
            "M01" => "MSO8202",
            "N01" => "MSO8102",
            "S01" => "SDS6032N",
            "bin" => "OldMachineType",
            _ => "Unknown",
        };
        Self { code, model_name }
    }
}

/// Optional embedded Digital Multimeter (`MUL`) reading.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MultimeterReading {
    pub mode: &'static str,
    pub unit: &'static str,
    pub value: f32,
    pub precision: i32,
    pub relative_enabled: bool,
    pub relative_value: Option<f32>,
}

/// Summary statistics for a channel's waveform in millivolts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelStats {
    pub min_mv: f64,
    pub max_mv: f64,
    pub vpp_mv: f64,
    pub mean_mv: f64,
    pub rms_mv: f64,
}

/// A single decoded oscilloscope channel (`CH1`, `CH2`, `CF1`, etc.).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelCapture {
    pub name: String,
    pub full_screen_samples: i32,
    pub sample_count: usize,
    pub low_move_num: i32,
    pub timebase_index: i32,
    pub zero_y_point: i32,
    pub voltbase_index: i32,
    pub attenuation_multiple: i32,
    pub attenuation_factor: i32,
    pub time_interval_us: f32,
    pub frequency_hz: f32,
    pub period_us: f32,
    pub voltage_per_point_mv: f32,
    pub stats: ChannelStats,
    /// Raw 16-bit signed ADC values.
    #[serde(skip_serializing)]
    pub raw_samples: Vec<i16>,
    /// Scaled waveform samples in millivolts (`mV`).
    pub samples_mv: Vec<f64>,
}

/// Complete decoded `SPB*` waveform capture.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaveformCapture {
    pub header: String,
    pub model: ModelInfo,
    pub declared_size: usize,
    pub multimeter: Option<MultimeterReading>,
    pub channels: Vec<ChannelCapture>,
}

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("file too short ({0} bytes) to be an SPB waveform")]
    TooShort(usize),
    #[error("invalid SPB magic header: expected 'SP...', got '{0}'")]
    InvalidMagic(String),
    #[error("unexpected end of data while reading {0}")]
    UnexpectedEof(&'static str),
    #[error("invalid block size {0} for {1}")]
    InvalidBlockSize(i32, String),
}

const DMM_MODES: [&str; 10] = [
    "", "ACV", "DCV", "DIODE", "C", "R", "ACA", "DCA", "BUZZER", "IN",
];
const DMM_UNITS: [&str; 13] = [
    "", "Ω", "kΩ", "MΩ", "uA", "mA", "A", "pF", "nF", "uF", "uV", "mV", "V",
];

fn read_i32_le(buf: &[u8], pos: &mut usize, ctx: &'static str) -> Result<i32, ParseError> {
    let slice = buf
        .get(*pos..*pos + 4)
        .ok_or(ParseError::UnexpectedEof(ctx))?;
    *pos += 4;
    Ok(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_f32_le(buf: &[u8], pos: &mut usize, ctx: &'static str) -> Result<f32, ParseError> {
    let slice = buf
        .get(*pos..*pos + 4)
        .ok_or(ParseError::UnexpectedEof(ctx))?;
    *pos += 4;
    Ok(f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn parse_multimeter(buf: &[u8], pos: &mut usize) -> Result<MultimeterReading, ParseError> {
    let blk_start = *pos;
    let blk_sz = read_i32_le(buf, pos, "MUL block size")?;
    if blk_sz < 24 {
        return Err(ParseError::InvalidBlockSize(blk_sz, "MUL".to_string()));
    }
    let mode_idx = read_i32_le(buf, pos, "MUL mode")?;
    let precision = read_i32_le(buf, pos, "MUL precision")?;
    let value = read_f32_le(buf, pos, "MUL value")?;
    let unit_idx = read_i32_le(buf, pos, "MUL unit")?;
    let rel_flag = read_i32_le(buf, pos, "MUL rel_flag")? != 0;
    let rel_val = read_f32_le(buf, pos, "MUL rel_value")?;

    let target_end = blk_start.saturating_add(blk_sz as usize);
    if target_end <= buf.len() {
        *pos = target_end;
    }

    let mode = usize::try_from(mode_idx)
        .ok()
        .and_then(|i| DMM_MODES.get(i).copied())
        .unwrap_or("UNKNOWN");
    let unit = usize::try_from(unit_idx)
        .ok()
        .and_then(|i| DMM_UNITS.get(i).copied())
        .unwrap_or("");

    Ok(MultimeterReading {
        mode,
        unit,
        value,
        precision,
        relative_enabled: rel_flag,
        relative_value: if rel_flag { Some(rel_val) } else { None },
    })
}

fn compute_stats(samples_mv: &[f64]) -> ChannelStats {
    if samples_mv.is_empty() {
        return ChannelStats {
            min_mv: 0.0,
            max_mv: 0.0,
            vpp_mv: 0.0,
            mean_mv: 0.0,
            rms_mv: 0.0,
        };
    }
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    for &v in samples_mv {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
        sum += v;
        sum_sq += v * v;
    }
    let n = samples_mv.len() as f64;
    ChannelStats {
        min_mv: min_v,
        max_mv: max_v,
        vpp_mv: max_v - min_v,
        mean_mv: sum / n,
        rms_mv: (sum_sq / n).sqrt(),
    }
}

/// Parses an `SPB*` binary waveform file.
pub fn parse_spb(buf: &[u8]) -> Result<WaveformCapture, ParseError> {
    if buf.len() < 10 {
        return Err(ParseError::TooShort(buf.len()));
    }
    let header = String::from_utf8_lossy(&buf[0..6]).to_string();
    if !header[..2].eq_ignore_ascii_case("SP") {
        return Err(ParseError::InvalidMagic(header));
    }
    let model = ModelInfo::from_header(&header);
    let mut pos = 6;
    let raw_size = read_i32_le(buf, &mut pos, "file size")?;
    let declared_size = raw_size.unsigned_abs() as usize;

    let mut multimeter = None;
    if buf.len().saturating_sub(pos) >= 5 && &buf[pos..pos + 3] == b"MUL" {
        pos += 5;
        multimeter = Some(parse_multimeter(buf, &mut pos)?);
    }

    let mut channels = Vec::new();
    while buf.len().saturating_sub(pos) > 47 {
        let tag_bytes = buf
            .get(pos..pos + 3)
            .ok_or(ParseError::UnexpectedEof("channel tag"))?;
        let tag = String::from_utf8_lossy(tag_bytes).to_string();
        if !tag.starts_with('C') && !tag.starts_with('c') {
            break;
        }
        pos += 3;
        let blk_start = pos;
        let blk_sz = read_i32_le(buf, &mut pos, "channel block size")?;
        if blk_sz < 48 {
            return Err(ParseError::InvalidBlockSize(blk_sz, tag));
        }
        let blk_end = blk_start.saturating_add(blk_sz as usize);

        let full_screen_samples = read_i32_le(buf, &mut pos, "full_screen_samples")?;
        let ad_count = read_i32_le(buf, &mut pos, "ad_collection_count")?;
        if ad_count <= 0 {
            pos = blk_end.min(buf.len());
            continue;
        }
        let low_move_num = read_i32_le(buf, &mut pos, "low_move_num")?;
        let timebase_index = read_i32_le(buf, &mut pos, "timebase_index")?;
        let zero_y_point = read_i32_le(buf, &mut pos, "zero_y_point")?;
        let voltbase_index = read_i32_le(buf, &mut pos, "voltbase_index")?;
        let attenuation_multiple = read_i32_le(buf, &mut pos, "attenuation_multiple")?;
        let time_interval_us = read_f32_le(buf, &mut pos, "time_interval_us")?;
        let frequency_hz = read_f32_le(buf, &mut pos, "frequency_hz")?;
        let period_us = read_f32_le(buf, &mut pos, "period_us")?;
        let voltage_per_point_mv = read_f32_le(buf, &mut pos, "voltage_per_point_mv")?;

        let sample_count = ad_count as usize;
        let atten_pow = u32::try_from(attenuation_multiple).unwrap_or(0).min(6);
        let attenuation_factor = 10i32.pow(atten_pow);
        let scale = f64::from(voltage_per_point_mv) * f64::from(attenuation_factor);

        let mut raw_samples = Vec::with_capacity(sample_count);
        let mut samples_mv = Vec::with_capacity(sample_count);
        for _ in 0..sample_count {
            let pair = buf
                .get(pos..pos + 2)
                .ok_or(ParseError::UnexpectedEof("ADC sample"))?;
            pos += 2;
            let raw = i16::from_le_bytes([pair[0], pair[1]]);
            raw_samples.push(raw);
            samples_mv.push(f64::from(raw) * scale);
        }

        let stats = compute_stats(&samples_mv);
        channels.push(ChannelCapture {
            name: tag,
            full_screen_samples,
            sample_count,
            low_move_num,
            timebase_index,
            zero_y_point,
            voltbase_index,
            attenuation_multiple,
            attenuation_factor,
            time_interval_us,
            frequency_hz,
            period_us,
            voltage_per_point_mv,
            stats,
            raw_samples,
            samples_mv,
        });

        pos = blk_end.min(buf.len());
    }

    Ok(WaveformCapture {
        header,
        model,
        declared_size,
        multimeter,
        channels,
    })
}

impl WaveformCapture {
    /// Exports all channels to CSV (`index,time_us,<CH1_mV>,<CH2_mV>,...`).
    pub fn to_csv(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        out.push_str("index,time_us");
        for ch in &self.channels {
            let _ = write!(out, ",{}_mV", ch.name);
        }
        out.push('\n');

        let max_len = self
            .channels
            .iter()
            .map(|c| c.samples_mv.len())
            .max()
            .unwrap_or(0);
        let dt_us = self
            .channels
            .first()
            .map(|c| f64::from(c.time_interval_us))
            .unwrap_or(0.0);

        for i in 0..max_len {
            let t = (i as f64) * dt_us;
            let _ = write!(out, "{i},{t:.6}");
            for ch in &self.channels {
                if let Some(&v) = ch.samples_mv.get(i) {
                    let _ = write!(out, ",{v:.4}");
                } else {
                    out.push(',');
                }
            }
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_spbv11_capture() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"SPBV11");
        buf.extend_from_slice(&100i32.to_le_bytes());
        buf.extend_from_slice(b"CH1");
        let samples: [i16; 4] = [-10, 0, 10, 20];
        let blk_sz = 48 + (samples.len() as i32) * 2;
        buf.extend_from_slice(&blk_sz.to_le_bytes());
        buf.extend_from_slice(&4i32.to_le_bytes()); // full_screen
        buf.extend_from_slice(&4i32.to_le_bytes()); // ad_count
        buf.extend_from_slice(&0i32.to_le_bytes()); // low_move
        buf.extend_from_slice(&14i32.to_le_bytes()); // timebase
        buf.extend_from_slice(&0i32.to_le_bytes()); // zero_y
        buf.extend_from_slice(&10i32.to_le_bytes()); // voltbase
        buf.extend_from_slice(&1i32.to_le_bytes()); // atten = 10^1 = 10x
        buf.extend_from_slice(&0.5f32.to_le_bytes()); // dt
        buf.extend_from_slice(&1000.0f32.to_le_bytes()); // freq
        buf.extend_from_slice(&1000.0f32.to_le_bytes()); // period
        buf.extend_from_slice(&2.0f32.to_le_bytes()); // v_per_pt
        for s in samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }

        let cap = parse_spb(&buf).expect("valid synthetic SPBV11");
        assert_eq!(cap.model.code, "V11");
        assert_eq!(cap.channels.len(), 1);
        let ch1 = &cap.channels[0];
        assert_eq!(ch1.attenuation_factor, 10);
        assert_eq!(ch1.samples_mv, vec![-200.0, 0.0, 200.0, 400.0]);
        assert!((ch1.stats.vpp_mv - 600.0).abs() < 1e-6);
        assert!(cap.to_csv().contains("index,time_us,CH1_mV"));
    }
}
