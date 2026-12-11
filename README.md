# AudioFix

AudioFix is a bulk audio editor for desktop. It scans files and folders of
audio, applies a configurable pipeline of operations to every file in one
pass via FFmpeg, and writes the results in a chosen format and folder
layout — with live per-file progress in a native window.

The app is a small Rust binary: an Axum HTTP server (bound to
`127.0.0.1:8787`) serves the web UI in `web/index.html`, and a native
window (via [`tao`](https://crates.io/crates/tao) / [`wry`](https://crates.io/crates/wry))
displays it. Closing the window exits the app.

## Features

- **Input:** files or folders (one path per line), optionally recursive.
  Supported inputs include WAV, MP3, FLAC, AAC, M4A, OGG, Opus, WMA, AIFF,
  WebM audio, MP4, ALAC, and W64.
- **Pipeline steps:** trim silence, normalize (loudnorm or peak), gain (dB),
  fade in/out, resample, and mono/stereo channel conversion.
- **Output formats:** WAV, FLAC, MP3, M4A/AAC, OGG, and Opus, with bitrate
  (lossy), sample-rate, and bit-depth (PCM/FLAC) options.
- **Output layouts:** flat folder, mirror source folders, a `_converted`
  suffix next to each source, or a `converted/` subfolder per source.
- **Dry run** preview, cancellation, and parallel processing (up to 8
  workers) on large batches.

## Prerequisites

Install these before building:

1. **Git** — to clone the repository.
2. **Rust** — the crate uses edition 2024, which requires **Rust 1.85 or
   newer**. Install it from <https://rustup.rs> (or update an existing
   install with `rustup update`), then confirm:

   ```sh
   rustc --version
   cargo --version
   ```

3. **Platform build requirements** — the native window uses the OS webview,
   so a C/C++ linker toolchain is also needed:
   - **Windows:** the Microsoft Visual C++ (MSVC) build tools (e.g. Visual
     Studio Build Tools with "Desktop development with C++"), and the
     Microsoft Edge WebView2 runtime at run time (preinstalled on Windows 11
     and recent Windows 10; otherwise install the
     [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)).
   - **macOS:** the Xcode Command Line Tools:
     ```sh
     xcode-select --install
     ```
   - **Linux (Debian/Ubuntu):** the GTK/WebKit development libraries used
     by `wry`:
     ```sh
     sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev
     ```

FFmpeg is **not** needed to compile, only to process audio at run time —
see [FFmpeg](#ffmpeg-ffprobe-required-at-runtime) below.

## Install and run from source

Clone the repository and enter it:

```sh
git clone <repository-url>
cd audiofix
```

Run it directly with Cargo (this fetches dependencies, builds, and launches
the app):

```sh
cargo run --release
```

A release build is recommended: the first build compiles all dependencies
and can take a few minutes. `cargo run` (without `--release`) also works
for development.

Alternatively, build once and run the binary yourself:

```sh
cargo build --release
```

- Windows: `.\target\release\audiofix.exe`
- macOS/Linux: `./target/release/audiofix`

Run the binary from the project root (see the note on `./bin` under
[FFmpeg](#ffmpeg-ffprobe-required-at-runtime)). On launch, the AudioFix
window opens; the local server is also reachable at
<http://localhost:8787> while the app is running — port 8787 must be free.

To stop the app, close its window (or press Ctrl+C in the terminal when
running via Cargo).

## FFmpeg / ffprobe (required at runtime)

AudioFix shells out to `ffmpeg` for processing and `ffprobe` for scanning
file metadata. It looks for them, in order:

1. The `FFMPEG_PATH` / `FFPROBE_PATH` environment variables.
2. A `bin/`, `tools/`, or project-root folder next to where you launched it
   (relative paths — so launch from the project root, or use option 1 or 3).
3. Your system `PATH`.

Easiest option: if FFmpeg is missing, the header of the AudioFix window
shows an **"install now"** link that downloads a static build into `./bin`
(one-time download; Windows: Gyan.dev 7.1 essentials, macOS: evermeet.cx,
Linux: johnvansickle static build). Or install FFmpeg yourself (e.g.
`winget install Gyan.FFmpeg` on Windows, `brew install ffmpeg` on macOS,
`sudo apt install ffmpeg` on Debian/Ubuntu) and make sure it is on `PATH`.

## Using the app

1. **Input** — paste file/folder paths (one per line) or use *Pick folder…*.
   Leave *Include subfolders* checked to recurse. The file table updates
   automatically as you type.
2. **Pipeline** — pick a step (trim silence, normalize, gain, fade,
   resample, channels), press *+ Add step*, and set its parameters. Steps
   run in the order added. At least one step (or a format change) is
   required to run.
3. **Output** — choose the destination folder, layout, format, bitrate,
   sample rate, and bit depth. *Dry run* is checked by default and only
   previews what would be written; uncheck it to actually convert.
4. **Run** — press *Start* to process the batch with per-file progress, or
   *Cancel* to stop it. While a run is starting, the status line and log
   narrate each preparation stage (validating settings, loading/scanning
   the file list, inspecting files, locating ffmpeg, preparing the output
   folder, configuring the pipeline). *Reset* clears the output panels
   and restores all settings to their initial values (keeping the input
   folder list); pressing it mid-run also cancels the run.

Sample files for trying things out are in `testdata/`
(`song.mp3`, `song.flac`, `trimmed_test.wav`).

## Project layout

```
src/main.rs    HTTP server, native window, job orchestration and progress (SSE)
src/scan.rs    Input scanning, ffprobe metadata, FFmpeg lookup/one-click install
src/job.rs     Pipeline → FFmpeg filter/codec arguments, destination layout
web/index.html User interface (embedded into the binary at compile time)
web/audiofix_logo.svg
testdata/      Sample audio files
```

## Troubleshooting

- **`Address already in use` / port 8787 unavailable** — another app (or a
  leftover AudioFix process) is using the port. Close it or stop the old
  process, then relaunch.
- **"ffmpeg not installed" in the header** — use the *install now* link, or
  install FFmpeg and put it on `PATH`, or set `FFMPEG_PATH`/`FFPROBE_PATH`.
  Remember the `./bin` lookup is relative to the directory you launch from.
- **Blank or missing window (Linux)** — the WebKitGTK/GTK libraries above
  are not installed; the app itself may still be serving on
  <http://localhost:8787>.
- **WebView2 errors (Windows)** — install the WebView2 Runtime linked in
  [Prerequisites](#prerequisites).

## License

Released under the MIT License — see [LICENSE](LICENSE).
