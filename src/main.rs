mod job;
mod scan;


use axum::response::Html;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use job::{JobConfig, JobEvent};
use std::convert::Infallible;
use std::process::Command;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

#[tokio::main]
async fn main() {
    println!("AudioFix starting on http://localhost:8787");
    let app = Router::new()
        .route("/", get(index))
        .route("/api/scan", post(api_scan))
        .route("/api/run", post(api_run))
        .route("/api/tools", get(api_tools))
        .route("/api/events", get(api_events))
        .route("/api/cancel", post(api_cancel))
        .route("/api/open-folder", post(api_open_folder))
        .route("/audiofix_logo.svg", get(logo))
        .route("/api/install-ffmpeg", post(api_install_ffmpeg))
        .route("/api/browse", post(api_browse))
        .route("/api/pick-output-dir", post(api_pick_output_dir));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787")
        .await
        .unwrap();

    // Run the HTTP server on a background thread; the native window
    // event loop must own the main thread.
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // Auto-install ffmpeg/ffprobe at startup if they aren't found.
    // Runs in the background so the window opens immediately; the UI
    // polls /api/tools and flips the banner to "ready" when it lands.
    tokio::spawn(ensure_ffmpeg_installed_at_startup());

    run_native_window();
    server.abort();
}

fn run_native_window() {
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::ControlFlow;
    use wry::WebViewBuilder;

    let event_loop = tao::event_loop::EventLoop::new();
    let window = tao::window::WindowBuilder::new()
        .with_title("AudioFix — Bulk Audio Editor")
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 900.0))
        .build(&event_loop)
        .expect("failed to create window");

    let _webview = WebViewBuilder::new(&window)
        .with_url("http://localhost:8787/")
        .build()
        .expect("failed to create webview");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Poll;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *control_flow = ControlFlow::Exit;
        }
        let _ = &window;
    });
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../web/index.html"))
}

async fn logo() -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        [("content-type", "image/svg+xml")],
        include_str!("../web/audiofix_logo.svg"),
    )
        .into_response()
}

static INSTALL_GUARD: Mutex<()> = Mutex::const_new(());

/// Download/install ffmpeg+ffprobe at most once at a time; no-op if present.
async fn install_ffmpeg_guarded() -> Result<String, String> {
    if scan::tools_installed() {
        return Ok("already installed".into());
    }
    let _guard = INSTALL_GUARD.lock().await;
    if scan::tools_installed() {
        return Ok("already installed".into());
    }
    tokio::task::spawn_blocking(scan::install_ffmpeg)
        .await
        .map_err(|e| e.to_string())?
}

async fn ensure_ffmpeg_installed_at_startup() {
    if scan::tools_installed() {
        return;
    }
    println!("ffmpeg/ffprobe not found — installing at startup…");
    match install_ffmpeg_guarded().await {
        Ok(msg) => println!("ffmpeg ready: {msg}"),
        Err(e) => eprintln!("ffmpeg auto-install failed: {e} (use “install now” in the banner to retry)"),
    }
}

async fn api_install_ffmpeg() -> Json<serde_json::Value> {
    match install_ffmpeg_guarded().await {
        Ok(msg) => Json(serde_json::json!({"ok": true, "message": msg})),
        Err(e) => Json(serde_json::json!({"ok": false, "error": e})),
    }
}

#[derive(serde::Deserialize)]
struct BrowseRequest {
    path: Option<String>,
}

async fn api_browse(Json(req): Json<BrowseRequest>) -> Json<serde_json::Value> {
    let result = tokio::task::spawn_blocking(move || browse_dirs(req.path.as_deref()))
        .await
        .unwrap();
    Json(result)
}

fn browse_dirs(path: Option<&str>) -> serde_json::Value {
    use std::path::PathBuf;
    let dir: PathBuf = match path {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => match std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
        {
            Ok(h) => PathBuf::from(h),
            Err(_) => PathBuf::from("."),
        },
    };
    let mut entries: Vec<serde_json::Value> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.filter_map(|e| e.ok()) {
            let p = entry.path();
            if p.is_dir() {
                entries.push(serde_json::json!({
                    "name": entry.file_name().to_string_lossy(),
                    "path": p.to_string_lossy(),
                }));
            }
        }
    }
    entries.sort_by(|a, b| {
        a["name"].as_str().unwrap_or("").to_lowercase()
            .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
    });
    serde_json::json!({
        "current": dir.to_string_lossy(),
        "parent": dir.parent().map(|p| p.to_string_lossy()),
        "dirs": entries,
    })
}

#[derive(serde::Deserialize)]
struct ScanRequest {
    inputs: Vec<String>,
    recursive: bool,
}

async fn api_scan(Json(req): Json<ScanRequest>) -> Json<serde_json::Value> {
    let res = tokio::task::spawn_blocking(move || scan::scan_inputs(&req.inputs, req.recursive))
        .await
        .unwrap();
    Json(serde_json::json!({
        "files": res.files,
        "skipped": res.skipped_dirs,
    }))
}

async fn api_tools() -> Json<serde_json::Value> {
    let ffmpeg = tokio::task::spawn_blocking(scan::ffmpeg_path)
        .await
        .unwrap();
    let ffprobe = tokio::task::spawn_blocking(scan::ffprobe_path)
        .await
        .unwrap();
    Json(serde_json::json!({
        "ffmpeg": ffmpeg, "ffprobe": ffprobe,
    }))
}

// ---- job runtime ----

static EVENT_TX: Mutex<Option<mpsc::UnboundedSender<String>>> = Mutex::const_new(None);
static CANCEL: Mutex<bool> = Mutex::const_new(false);
static RUNNING: Mutex<bool> = Mutex::const_new(false);

async fn api_events() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut guard = EVENT_TX.lock().await;
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    *guard = Some(tx);
    drop(guard);

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|msg| (Ok(Event::default().data(msg)), rx))
    });
    Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}

#[derive(serde::Deserialize)]
struct RunRequest {
    #[serde(flatten)]
    config: JobConfig,
}

async fn api_run(Json(req): Json<RunRequest>) -> Json<serde_json::Value> {
    // One job at a time: Reset/Cancel lets the user start again right
    // away, but a cancelled job may still be finishing its current file.
    // Refuse a concurrent run rather than interleaving two jobs' events.
    {
        let mut running = RUNNING.lock().await;
        if *running {
            return Json(serde_json::json!({
                "started": false,
                "error": "A run is already in progress — wait for it to finish (or press Cancel, then wait a moment) before starting another.",
            }));
        }
        *running = true;
    }
    *CANCEL.lock().await = false;
    let cfg = req.config;
    let result = tokio::task::spawn_blocking(move || run_job(cfg)).await;
    *RUNNING.lock().await = false;
    match result {
        Ok(_) => Json(serde_json::json!({"started": true})),
        Err(e) => Json(serde_json::json!({"started": false, "error": e.to_string()})),
    }
}

async fn api_cancel() -> Json<serde_json::Value> {
    *CANCEL.lock().await = true;
    Json(serde_json::json!({"cancelled": true}))
}

#[derive(serde::Deserialize)]
struct OpenFolderRequest {
    path: String,
}

async fn api_open_folder(Json(req): Json<OpenFolderRequest>) -> Json<serde_json::Value> {
    let _ = open::that_detached(&req.path);
    Json(serde_json::json!({"ok": true}))
}

async fn api_pick_output_dir(Json(req): Json<BrowseRequest>) -> Json<serde_json::Value> {
    let result = tokio::task::spawn_blocking(move || browse_dirs(req.path.as_deref()))
        .await
        .unwrap();
    Json(result)
}



fn send_event(ev: &JobEvent) {
    if let Some(tx) = EVENT_TX.blocking_lock().as_ref() {
        let _ = tx.send(serde_json::to_string(ev).unwrap());
    }
}

/// Report a startup/preparation stage so the UI can show what the run is
/// doing instead of sitting on "Starting…".
fn send_stage(message: String, major: bool) {
    send_event(&JobEvent::Stage { message, major });
}

fn run_job(cfg: JobConfig) {
    send_stage("Validating pipeline configuration…".into(), true);
    // Guard: refuse a no-op job (no operations AND no format/parameter change).
    let has_filter_ops = !job::build_filter_args(&cfg.operations).0.is_empty();
    let is_format_change = cfg.output_format != "wav";
    if !has_filter_ops && !is_format_change {
        send_event(&JobEvent::FileDone {
            index: 0,
            name: "(job)".into(),
            ok: false,
            message: "No operations configured — output would be identical to input. Add a pipeline step or change the output format.".into(),
        });
        send_event(&JobEvent::Finished { ok: 0, failed: 0, skipped: 0 });
        return;
    }

    send_stage(
        format!(
            "Loading file list — scanning {} input(s) for audio files{}…",
            cfg.inputs.len(),
            if cfg.recursive { " (including subfolders)" } else { "" }
        ),
        true,
    );
    // Scanning/probing is usually the long silent stretch before the
    // first `Started` event, so report per-file progress (throttled to
    // roughly 100 updates) while it runs.
    let mut last_scan_report = 0usize;
    let scan = scan::scan_inputs_with_progress(&cfg.inputs, cfg.recursive, |done, total, path| {
        let step = (total / 100).max(1);
        if done == 1 || done == total || done.saturating_sub(last_scan_report) >= step {
            last_scan_report = done;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            send_stage(
                format!("Inspecting audio file {done} of {total}: {name}…"),
                false,
            );
        }
    });
    let files: Vec<scan::MediaInfo> = scan.files;
    if files.is_empty() {
        send_event(&JobEvent::FileDone {
            index: 0,
            name: "(job)".into(),
            ok: false,
            message: format!(
                "No audio files found under {} (recursive={}).",
                cfg.inputs.join("; "),
                cfg.recursive
            ),
        });
        send_event(&JobEvent::Finished {
            ok: 0,
            failed: 0,
            skipped: 0,
        });
        return;
    }
    send_stage(
        format!(
            "File list loaded — found {} audio file(s). Checking for ffmpeg…",
            files.len()
        ),
        true,
    );

    *FILE_DURS.blocking_lock() = files.iter().map(|f| f.duration_secs).collect();

    let ffmpeg = match scan::ffmpeg_path() {
        Some(f) => Arc::new(f),
        None => {
            send_event(&JobEvent::FileDone {
                index: 0,
                name: "(job)".into(),
                ok: false,
                message: "ffmpeg not found — it installs automatically at startup; wait for the banner to show “ffmpeg ready” (or set FFMPEG_PATH). Files were scanned but nothing was converted.".into(),
            });
            send_event(&JobEvent::Finished {
                ok: 0,
                failed: 0,
                skipped: files.len(),
            });
            return;
        }
    };

    let out_root = std::path::PathBuf::from(&cfg.output_dir);
    if cfg.dry_run {
        send_stage(
            format!(
                "ffmpeg ready — dry run, so no output folder will be created or written ({} file(s) will be previewed)…",
                files.len()
            ),
            true,
        );
    } else {
        send_stage(
            format!(
                "ffmpeg ready — preparing output folder {}…",
                out_root.display()
            ),
            true,
        );
        let _ = std::fs::create_dir_all(&out_root);
    }

    send_stage(
        format!(
            "Configuring pipeline — {} step(s) for {} output{}…",
            cfg.operations.len(),
            cfg.output_format.to_uppercase(),
            if has_filter_ops {
                ""
            } else {
                " (format change only)"
            }
        ),
        true,
    );
    let (filters, _globals) = job::build_filter_args(&cfg.operations);
    let codec = job::codec_args(&cfg);

    // limit concurrency to CPU cores
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    send_stage(
        format!(
            "Starting {} worker(s) to process {} file(s){}…",
            workers,
            files.len(),
            if cfg.dry_run { " (dry run)" } else { "" }
        ),
        true,
    );
    // Only now is preparation over: `Started` switches the UI from the
    // indeterminate startup stages to determinate per-file progress.
    send_event(&JobEvent::Started { total: files.len() });
    let work: std::sync::Mutex<std::collections::VecDeque<usize>> =
        std::sync::Mutex::new((0..files.len()).collect());
    let ok_count = std::sync::atomic::AtomicUsize::new(0);
    let fail_count = std::sync::atomic::AtomicUsize::new(0);

    std::thread::scope(|s| {
        for _ in 0..workers {
            let work = &work;
            let files = &files;
            let cfg = &cfg;
            let ffmpeg = &ffmpeg;
            let filters = &filters;
            let codec = &codec;
            let out_root = &out_root;
            let ok = &ok_count;
            let fail = &fail_count;
            s.spawn(move || {
                loop {
                    let index = {
                        let mut w = work.lock().unwrap();
                        match w.pop_front() {
                            Some(i) => i,
                            None => break,
                        }
                    };
                    if *CANCEL.blocking_lock() {
                        fail.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        send_event(&JobEvent::FileDone {
                            index,
                            name: files[index].name.clone(),
                            ok: false,
                            message: "cancelled".into(),
                        });
                        continue;
                    }
                    send_event(&JobEvent::FileStart {
                        index,
                        name: files[index].name.clone(),
                    });
                    let (okk, msg) = process_file(
                        index,
                        files,
                        cfg,
                        ffmpeg,
                        filters,
                        codec,
                        out_root,
                    );
                    if okk {
                        ok.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    } else {
                        fail.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    send_event(&JobEvent::FileDone {
                        index,
                        name: files[index].name.clone(),
                        ok: okk,
                        message: msg,
                    });
                }
            });
        }
    });

    send_event(&JobEvent::Finished {
        ok: ok_count.load(std::sync::atomic::Ordering::Relaxed),
        failed: fail_count.load(std::sync::atomic::Ordering::Relaxed),
        skipped: 0,
    });
}

fn process_file(
    index: usize,
    files: &[scan::MediaInfo],
    cfg: &JobConfig,
    ffmpeg: &str,
    filters: &[String],
    codec: &[String],
    out_root: &std::path::Path,
) -> (bool, String) {
    let src = std::path::Path::new(&files[index].path);
    let dest = job::destination_for(src, cfg, out_root);

    if dest.exists() && !cfg.overwrite {
        if cfg.destination_mode == "suffix"
            || cfg.destination_mode == "subfolder"
            || cfg.destination_mode == "none"
            || cfg.destination_mode == "mirror"
        {
            // auto-rename with counter
            let mut counter = 1;
            let mut dest2 = dest.clone();
            let stem = dest
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let ext = dest
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            while dest2.exists() {
                dest2 = dest.with_file_name(format!("{stem} ({counter}).{ext}"));
                counter += 1;
            }
            return do_convert(
                cfg,
                ffmpeg,
                filters,
                codec,
                src,
                &dest2,
                out_root,
                index,
                &files[index].name,
            );
        }
        return (false, "exists".into());
    }
    do_convert(
        cfg,
        ffmpeg,
        filters,
        codec,
        src,
        &dest,
        out_root,
        index,
        &files[index].name,
    )
}

fn do_convert(
    cfg: &JobConfig,
    ffmpeg: &str,
    filters: &[String],
    codec: &[String],
    src: &std::path::Path,
    dest: &std::path::Path,
    out_root: &std::path::Path,
    file_index: usize,
    file_name: &str,
) -> (bool, String) {
    if cfg.dry_run {
        let desc = if filters.is_empty() {
            "copy/convert".to_string()
        } else {
            filters.join(",")
        };
        return (true, format!("would write {} [{desc}]", dest.display()));
    }
    if let Some(parent) = dest.parent() {
        if parent != out_root {
            let _ = std::fs::create_dir_all(parent);
        }
    }

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-i".into(),
        src.to_string_lossy().into_owned(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
    ];
    if !filters.is_empty() {
        args.push("-af".into());
        args.push(filters.join(","));
    }
    args.extend(codec.iter().cloned());
    args.push("-map".into());
    args.push("0:a".into());
    args.push(dest.to_string_lossy().into_owned());

    match Command::new(ffmpeg)
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // Stream ffmpeg's -progress output: lines like "out_time_us=1234567"
            if let Some(stdout) = child.stdout.take() {
                use std::io::{BufRead, BufReader};
                let total = files_total_dur(file_index);
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(v) = line.strip_prefix("out_time_us=") {
                        if let Ok(us) = v.trim().parse::<f64>() {
                            let pct = if total > 0.0 {
                                ((us / 1_000_000.0) / total * 100.0).clamp(0.0, 100.0)
                            } else {
                                0.0
                            };
                            send_event(&JobEvent::FileProgress {
                                index: file_index,
                                name: file_name.to_string(),
                                percent: pct,
                            });
                        }
                    }
                }
            }
            match child.wait() {
                Ok(st) if st.success() => (true, "ok".into()),
                Ok(_) => (false, "ffmpeg failed".into()),
                Err(e) => (false, e.to_string()),
            }
        }
        Err(e) => (false, e.to_string()),
    }
}

// File durations captured at job start for percent computation
static FILE_DURS: Mutex<Vec<f64>> = Mutex::const_new(Vec::new());

fn files_total_dur(i: usize) -> f64 {
    FILE_DURS.blocking_lock().get(i).copied().unwrap_or(0.0)
}
