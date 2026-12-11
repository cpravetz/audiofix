use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::process::Command;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: String,
    pub name: String,
    pub format: String,
    pub duration_secs: f64,
    pub size_bytes: u64,
    pub channels: u32,
    pub sample_rate: u32,
    pub bitrate_kbps: u32,
    pub error: Option<String>,
}

pub const AUDIO_EXTS: &[&str] = &[
    "wav", "mp3", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aiff", "aif", "webm",
    "mp4", "alac", "w64",
];

pub fn tools_dir() -> std::path::PathBuf {
    // Anchor to the executable location, not the cwd: the app is typically
    // double-clicked from target\release\, where a relative "bin" is wrong.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Prefer an existing bin/ at or above the exe dir (project layout:
            // target\release\audiofix.exe -> <root>\bin).
            let mut cur = Some(dir.to_path_buf());
            for _ in 0..5 {
                match cur {
                    Some(d) => {
                        let candidate = d.join("bin");
                        if candidate.is_dir() {
                            return candidate;
                        }
                        cur = d.parent().map(|p| p.to_path_buf());
                    }
                    None => break,
                }
            }
            return dir.join("bin");
        }
    }
    std::path::PathBuf::from("bin")
}

/// OS-specific FFmpeg download URL for first-run install.
pub fn ffmpeg_download_url() -> &'static str {
    if cfg!(target_os = "macos") {
        "https://evermeet.cx/ffmpeg/getrelease/zip"
    } else if cfg!(windows) {
        "https://github.com/GyanD/codexffmpeg/releases/download/7.1/ffmpeg-7.1-essentials_build.zip"
    } else {
        "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz"
    }
}

pub fn tools_installed() -> bool {
    ffmpeg_path().is_some() && ffprobe_path().is_some()
}

/// Download and install ffmpeg/ffprobe into ./bin for the current OS.
pub fn install_ffmpeg() -> Result<String, String> {
    use std::io::Read;
    std::fs::create_dir_all(tools_dir()).map_err(|e| e.to_string())?;
    let url = ffmpeg_download_url();
    println!("Downloading ffmpeg from {url}...");

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| format!("client build failed: {e}"))?;
    let mut resp = client.get(url).send().map_err(|e| format!("download failed: {e}"))?;
    let mut archive_bytes: Vec<u8> = Vec::new();
    resp.read_to_end(&mut archive_bytes).map_err(|e| e.to_string())?;
    println!("Downloaded {} bytes", archive_bytes.len());

    if cfg!(target_os = "macos") {
        // evermeet zip contains bare ffmpeg/ffprobe binaries
        extract_zip(&archive_bytes, &tools_dir(), &[
            "ffmpeg".into(), "ffprobe".into(),
        ])?;
    } else if cfg!(windows) {
        // gyan zip: ffmpeg-7.1-essentials_build/bin/ffmpeg.exe ...
        extract_zip_matching(&archive_bytes, &tools_dir(), &["ffmpeg.exe", "ffprobe.exe"])?;
    } else {
        // linux tar.xz: ffmpeg-*-amd64-static/ffmpeg ...
        extract_tarxz_matching(&archive_bytes, &tools_dir(), &["ffmpeg", "ffprobe"])?;
    }

    #[cfg(unix)]
    for tool in ["ffmpeg", "ffprobe"] {
        let p = tools_dir().join(tool);
        if p.exists() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }

    if tools_installed() {
        Ok("installed".into())
    } else {
        Err("installed but ffmpeg/ffprobe still not found".into())
    }
}

fn extract_zip(bytes: &[u8], dest: &Path, names: &[String]) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let fname = f.name().rsplit('/').next().unwrap_or("").to_string();
        if names.contains(&fname) {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut out).map_err(|e| e.to_string())?;
            std::fs::write(dest.join(&fname), out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn extract_zip_matching(bytes: &[u8], dest: &Path, suffixes: &[&str]) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let fname = f.name().rsplit('/').next().unwrap_or("").to_string();
        if suffixes.iter().any(|s| fname.ends_with(s)) {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut out).map_err(|e| e.to_string())?;
            std::fs::write(dest.join(&fname), out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn extract_tarxz_matching(bytes: &[u8], dest: &Path, names: &[&str]) -> Result<(), String> {
    let xz = xz2::read::XzDecoder::new(std::io::Cursor::new(bytes));
    let mut tar = tar::Archive::new(xz);
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let fname = entry.path().map_err(|e| e.to_string())?
            .file_name().unwrap_or_default().to_string_lossy().into_owned();
        if names.contains(&fname.as_str()) {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut out).map_err(|e| e.to_string())?;
            std::fs::write(dest.join(&fname), out).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn find_tool(tool: &str) -> Option<String> {
    // Allow override via env, else bundled bin/ folder or PATH.
    if let Ok(p) = std::env::var(format!("{}_PATH", tool.to_uppercase())) {
        if Path::new(&p).exists() {
            return Some(p);
        }
    }
    let exe = if cfg!(windows) { format!("{tool}.exe") } else { tool.to_string() };

    // Search relative to the executable first (cwd is unreliable: a
    // double-clicked target\release\audiofix.exe has cwd = target\release\).
    // Walk up a few ancestors so the project layout
    // (<root>\bin\ffmpeg.exe, exe in <root>\target\release\) resolves too.
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe_path) = std::env::current_exe() {
        let mut cur = exe_path.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            match cur {
                Some(d) => {
                    dirs.push(d.join("bin"));
                    dirs.push(d.clone());
                    cur = d.parent().map(|p| p.to_path_buf());
                }
                None => break,
            }
        }
    }
    // Legacy cwd-relative fallbacks.
    dirs.push(std::path::PathBuf::from("bin"));
    dirs.push(std::path::PathBuf::from("tools"));
    dirs.push(std::path::PathBuf::from("."));

    for dir in &dirs {
        let candidate = dir.join(&exe);
        if candidate.exists() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    if Command::new(&exe).arg("-version").output().is_ok() {
        return Some(exe);
    }
    None
}

pub fn ffmpeg_path() -> Option<String> {
    find_tool("ffmpeg")
}
pub fn ffprobe_path() -> Option<String> {
    find_tool("ffprobe")
}

pub struct ScanResult {
    pub files: Vec<MediaInfo>,
    pub skipped_dirs: Vec<String>,
}

/// Scan a list of files and/or folders (recursive) for supported audio files.
pub fn scan_inputs(inputs: &[String], recursive: bool) -> ScanResult {
    scan_inputs_with_progress(inputs, recursive, |_, _, _| {})
}

/// Like [`scan_inputs`], but invokes `on_file(done, total, path)` before
/// inspecting each audio file (1-based `done`), so callers can report
/// progress during what is usually the slowest part of a scan.
pub fn scan_inputs_with_progress<F: FnMut(usize, usize, &Path)>(
    inputs: &[String],
    recursive: bool,
    mut on_file: F,
) -> ScanResult {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    let mut skipped_dirs = Vec::new();

    for input in inputs {
        let p = Path::new(input);
        if p.is_file() {
            paths.push(p.to_path_buf());
        } else if p.is_dir() {
            let walker = if recursive {
                WalkDir::new(p)
            } else {
                WalkDir::new(p).max_depth(1)
            };
            for entry in walker.into_iter().filter_map(|e| e.ok()) {
                if entry.file_type().is_file() {
                    paths.push(entry.path().to_path_buf());
                }
            }
        } else {
            skipped_dirs.push(input.clone());
        }
    }

    let ffmpeg_ok = ffprobe_path().is_some();
    let audio_paths: Vec<std::path::PathBuf> = paths
        .into_iter()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
                .unwrap_or(false)
        })
        .collect();
    let total = audio_paths.len();
    let mut files = Vec::new();
    for (i, p) in audio_paths.iter().enumerate() {
        on_file(i + 1, total, p);
        files.push(if ffmpeg_ok {
            probe_file(p)
        } else {
            MediaInfo {
                path: p.to_string_lossy().into_owned(),
                name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                format: p.extension().unwrap_or_default().to_string_lossy().into_owned(),
                duration_secs: 0.0,
                size_bytes: p.metadata().map(|m| m.len()).unwrap_or(0),
                channels: 0,
                sample_rate: 0,
                bitrate_kbps: 0,
                error: Some("ffprobe not found".into()),
            }
        });
    }
    files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    ScanResult { files, skipped_dirs }
}

fn probe_file(path: &Path) -> MediaInfo {
    let default = MediaInfo {
        path: path.to_string_lossy().into_owned(),
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        format: path.extension().unwrap_or_default().to_string_lossy().into_owned(),
        duration_secs: 0.0,
        size_bytes: path.metadata().map(|m| m.len()).unwrap_or(0),
        channels: 0,
        sample_rate: 0,
        bitrate_kbps: 0,
        error: None,
    };

    let ffprobe = match ffprobe_path() {
        Some(t) => t,
        None => return default,
    };

    let output = Command::new(&ffprobe)
        .args([
            "-v", "error",
            "-print_format", "json",
            "-show_format", "-show_streams",
        ])
        .arg(path)
        .output();

    let out = match output {
        Ok(o) if o.status.success() => o.stdout,
        Ok(o) => {
            return MediaInfo {
                error: Some(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("probe failed").into()),
                ..default
            }
        }
        Err(e) => {
            return MediaInfo { error: Some(e.to_string()), ..default };
        }
    };

    let json: Value = match serde_json::from_slice(&out) {
        Ok(v) => v,
        Err(_) => return default,
    };

    let mut info = default;
    if let Some(fmt) = json.get("format") {
        info.format = fmt.get("format_name").and_then(|v| v.as_str()).unwrap_or("").into();
        info.duration_secs = fmt.get("duration").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        info.bitrate_kbps = fmt
            .get("bit_rate")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .map(|b| (b / 1000) as u32)
            .unwrap_or(0);
    }
    // prefer first audio stream for channel / sample-rate info
    if let Some(streams) = json.get("streams").and_then(|v| v.as_array()) {
        if let Some(st) = streams.iter().find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio")) {
            info.channels = st.get("channels").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            info.sample_rate = st
                .get("sample_rate")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if info.format.is_empty() {
                info.format = st.get("codec_name").and_then(|v| v.as_str()).unwrap_or("").into();
            }
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_honours_recursive_flag() {
        let root = std::env::temp_dir().join(format!("audiofix-scan-test-{}", std::process::id()));
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(root.join("top.wav"), b"").unwrap();
        std::fs::write(sub.join("nested.wav"), b"").unwrap();

        let inputs = vec![root.to_string_lossy().into_owned()];
        let flat = scan_inputs(&inputs, false);
        let deep = scan_inputs(&inputs, true);

        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(flat.files.len(), 1, "non-recursive scan should see top-level only");
        assert_eq!(deep.files.len(), 2, "recursive scan should see subfolder files");
    }

    #[test]
    fn scan_progress_reports_each_audio_file() {
        let root = std::env::temp_dir().join(format!("audiofix-scan-progress-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.wav"), b"").unwrap();
        std::fs::write(root.join("b.wav"), b"").unwrap();
        std::fs::write(root.join("notes.txt"), b"").unwrap();

        let inputs = vec![root.to_string_lossy().into_owned()];
        let mut seen: Vec<(usize, usize, String)> = Vec::new();
        let res = scan_inputs_with_progress(&inputs, true, |done, total, path| {
            seen.push((done, total, path.file_name().unwrap().to_string_lossy().into_owned()));
        });

        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(res.files.len(), 2);
        assert_eq!(seen.len(), 2, "progress should fire once per audio file, not per file on disk");
        assert_eq!(seen[0].0, 1);
        assert_eq!(seen[0].1, 2);
        assert_eq!(seen[1].0, 2);
        assert_eq!(seen[1].1, 2);
    }

    #[test]
    fn ffmpeg_found_from_foreign_cwd() {
        // Simulate launching from target\release\ (or anywhere != project
        // root): bundled bin\ must still be found relative to the exe.
        let orig_cwd = std::env::current_dir().unwrap();
        let foreign = std::env::temp_dir();
        std::env::set_current_dir(&foreign).unwrap();
        // Skip if this checkout has no bundled ffmpeg to find.
        let bundled = std::env::current_exe().ok().and_then(|e| {
            let mut cur = e.parent().map(|p| p.to_path_buf());
            for _ in 0..5 {
                match cur {
                    Some(d) => {
                        let c = d.join("bin").join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
                        if c.exists() { return Some(c); }
                        cur = d.parent().map(|p| p.to_path_buf());
                    }
                    None => break,
                }
            }
            None
        });
        let found = ffmpeg_path();
        std::env::set_current_dir(&orig_cwd).unwrap();
        if bundled.is_some() {
            assert!(found.is_some(), "ffmpeg must be found relative to the exe, not cwd");
        }
    }
}
