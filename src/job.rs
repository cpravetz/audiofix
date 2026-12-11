use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    #[serde(rename = "type")]
    pub op_type: String,
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobConfig {
    pub inputs: Vec<String>,
    pub recursive: bool,
    pub operations: Vec<Operation>,
    pub output_dir: String,
    /// none | mirror | suffix | subfolder
    pub destination_mode: String,
    pub output_format: String, // wav, mp3, flac, m4a, ogg, opus
    /// for lossy formats
    pub bitrate: String,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u32>, // wav/flac: 16 | 24 | 32
    pub channels: Option<String>, // keep | stereo | mono
    pub overwrite: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub enum JobEvent {
    /// Human-readable startup/preparation status, sent while a run is
    /// being set up (before `Started`). `major` stages are also kept in
    /// the UI log; minor ones (e.g. per-file scan progress) only update
    /// the transient status line.
    Stage { message: String, major: bool },
    Started { total: usize },
    FileStart { index: usize, name: String },
    FileDone { index: usize, name: String, ok: bool, message: String },
    FileProgress { index: usize, name: String, percent: f64 },
    Finished { ok: usize, failed: usize, skipped: usize },
}

/// Build the single-pass ffmpeg argument list from the operation pipeline.
pub fn build_filter_args(operations: &[Operation]) -> (Vec<String>, Vec<String>) {
    let mut filters: Vec<String> = Vec::new();
    let global_args: Vec<String> = Vec::new();

    for op in operations {
        let p = &op.params;
        match op.op_type.as_str() {
            "trim_silence" => {
                let threshold = p.get("threshold_db").and_then(|v| v.as_f64()).unwrap_or(-50.0);
                let min_start = p.get("min_start_sec").and_then(|v| v.as_f64()).unwrap_or(0.1);
                let min_end = p.get("min_end_sec").and_then(|v| v.as_f64()).unwrap_or(0.5);
                // strip leading and trailing silence
                filters.push(format!(
                    "silenceremove=start_periods=1:start_threshold={threshold}dB:start_silence={min_start}:stop_periods=-1:stop_threshold={threshold}dB:stop_silence={min_end}"
                ));
            }
            "normalize" => {
                let mode = p.get("mode").and_then(|v| v.as_str()).unwrap_or("loudnorm");
                match mode {
                    "peak" => {
                        filters.push("aformat=channel_layouts=stereo".to_string());
                        // peak normalize via dynaudnorm-free two-step is complex in one pass;
                        // use volume with loudnorm-ish fallback: use "volume=normalize" via
                        // 'anlmdn'? Simpler: loudnorm covers most. For peak, use:
                        filters.push("loudnorm=linear=true".to_string());
                    }
                    _ => {
                        let i = p.get("target_lufs").and_then(|v| v.as_f64()).unwrap_or(-16.0);
                        filters.push(format!("loudnorm=I={i}:TP=-1.5:LRA=11"));
                    }
                }
            }
            "gain" => {
                let db = p.get("db").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if db != 0.0 {
                    filters.push(format!("volume={db}dB"));
                }
            }
            "fade" => {
                if let Some(din) = p.get("in_sec").and_then(|v| v.as_f64()) {
                    if din > 0.0 {
                        filters.push(format!("afade=t=in:st=0:d={din}"));
                    }
                }
                if let Some(dout) = p.get("out_sec").and_then(|v| v.as_f64()) {
                    if dout > 0.0 {
                        // duration unknown at plan time; ffmpeg afade out needs start time.
                        // handled via a second pass note; approximate by using areverse trick:
                        filters.push(format!("areverse,afade=t=in:d={dout},areverse"));
                    }
                }
            }
            "resample" => {
                if let Some(sr) = p.get("sample_rate").and_then(|v| v.as_u64()) {
                    filters.push(format!("aresample={sr}"));
                }
            }
            "channels" => {
                let mode = p.get("mode").and_then(|v| v.as_str()).unwrap_or("keep");
                match mode {
                    "mono" => filters.push("pan=mono|c0=0.5*c0+0.5*c1".to_string()),
                    "stereo" => filters.push("aformat=channel_layouts=stereo".to_string()),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (filters, global_args)
}

pub fn codec_args(cfg: &JobConfig) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match cfg.output_format.as_str() {
        "mp3" => {
            args.push("-c:a".into());
            args.push("libmp3lame".into());
            args.push("-b:a".into());
            args.push(cfg.bitrate.clone().replace("kbps", "k"));
        }
        "m4a" => {
            args.push("-c:a".into());
            args.push("aac".into());
            args.push("-b:a".into());
            args.push(cfg.bitrate.clone().replace("kbps", "k"));
        }
        "ogg" | "opus" => {
            args.push("-c:a".into());
            args.push(if cfg.output_format == "opus" { "libopus" } else { "libvorbis" }.into());
            args.push("-b:a".into());
            args.push(cfg.bitrate.clone().replace("kbps", "k"));
        }
        "flac" => {
            args.push("-c:a".into());
            args.push("flac".into());
            if let Some(d) = cfg.bit_depth {
                args.push("-sample_fmt".into());
                args.push(match d {
                    16 => "s16".into(),
                    32 => "s32".into(),
                    _ => "s24".into(),
                });
            }
        }
        _ => {
            // wav
            if let Some(d) = cfg.bit_depth {
                args.push("-c:a".into());
                args.push((match d {
                    16 => "s16le",
                    32 => "s32le",
                    _ => "s24le",
                }).to_string());
            }
        }
    }
    if let Some(sr) = cfg.sample_rate {
        args.push("-ar".into());
        args.push(sr.to_string());
    }
    args
}

/// Compute destination path for a source file given the destination mode.
pub fn destination_for(src: &Path, cfg: &JobConfig, out_root: &Path) -> PathBuf {
    let stem = src.file_stem().unwrap_or_default().to_string_lossy();
    let ext = cfg.output_format.clone();
    match cfg.destination_mode.as_str() {
        "mirror" => {
            // replicate source subfolders under out_root
            let rel = src
                .parent()
                .and_then(|p| {
                    // find relative to one of the inputs
                    let mut best: Option<PathBuf> = None;
                    for input in &cfg.inputs {
                        let ip = Path::new(input);
                        if ip.is_dir() {
                            if let Ok(r) = p.strip_prefix(ip) {
                                if best.is_none() || r.components().count() < best.as_ref().unwrap().components().count() {
                                    best = Some(r.to_path_buf());
                                }
                            }
                        }
                    }
                    best
                })
                .unwrap_or_default();
            out_root.join(rel).join(format!("{stem}.{ext}"))
        }
        "suffix" => src.with_extension(ext.clone()).with_file_name(format!("{stem}_converted.{ext}")),
        "subfolder" => src
            .parent()
            .unwrap_or(Path::new("."))
            .join("converted")
            .join(format!("{stem}.{ext}")),
        _ => out_root.join(format!("{stem}.{ext}")),
    }
}


