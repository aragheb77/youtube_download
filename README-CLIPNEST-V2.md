# ClipNest v2 — lightweight Windows downloader

ClipNest v2 is a separate rewrite of the original Python/Tkinter app. The legacy implementation remains in `youtube_downloader.py` while v2 is developed and verified on the `tauri-v2-rewrite` branch.

## Technology decision

- **Rust + Tauri 2** for the native Windows shell and process orchestration.
- **React + TypeScript** for a modern, responsive, bilingual (English/Arabic RTL) interface.
- **System WebView2** for UI rendering; Chromium is not bundled into the application.
- **yt-dlp** as a separately installed, updatable downloader executable.
- **Deno** as yt-dlp's JavaScript runtime for current YouTube extraction and EJS challenge components.
- **FFmpeg/FFprobe** installed on demand for merging separate video/audio streams, section downloads, and MP3 extraction.

The frontend cannot execute arbitrary shell commands. It can invoke only the narrowly scoped Rust commands registered by the app. URL validation, process argument construction, download folder selection, and cancellation are handled in Rust. No API keys or remote font/CDN dependencies are required by the UI. The installer does not embed yt-dlp, Deno, or FFmpeg; its post-install setup downloads them to the user's local app-data tools folder and verifies SHA-256 checksums before activation. The in-app repair path uses staged downloads and preserves existing binaries if a download or checksum fails. FFmpeg runtime DLLs are installed beside FFmpeg/FFprobe. This keeps the installer small while requiring an internet connection for initial tool setup and updates.

## UX

- Select **Single video** or **Playlist** before entering a URL.
- The layout uses conditional sections, not tabs.
- Playlist metadata is requested in flat mode to avoid resolving every playlist item before the preview appears. The first item is rendered from the same flat metadata response, avoiding a redundant extractor pass and reducing long-playlist timeout risk.
- Playlist items and total sizes are shown as approximate estimates. Playlist size estimates use available duration/bitrate metadata; they are not guaranteed exact sizes.
- Partial downloads are offered only for supported single-video sources. Start/end values are checked in the UI and again against authoritative video duration in Rust; playlists and unsupported streaming protocols are rejected.
- English and Arabic switch from the globe control. Arabic uses RTL layout.
- Completion offers Browse downloaded files or OK.

## Build on Windows

Requirements: Node.js 20+, Rust stable/MSVC toolchain, Visual Studio C++ Build Tools, and NSIS.

The GitHub Actions workflow generates the app icon, builds the frontend, formats and tests Rust, validates the installer script, provisions all four real Windows tools in a clean temporary directory, smoke-tests each executable, and creates a Windows NSIS installer with a SHA-256 checksum:

```powershell
npm install
npx tauri icon assets/clipnest.svg
npm run build
npx tauri build --bundles nsis
```

The application EXE and installer intentionally exclude large third-party media tools. First-run setup downloads the official yt-dlp Windows release and checksum, the official Deno Windows release and checksum, and Gyan.dev's FFmpeg essentials archive and matching SHA-256 file. The app verifies each download before replacing the installed executable.

## Third-party tools

Builds download yt-dlp nightly and Deno from their official GitHub releases and FFmpeg essentials from Gyan.dev. Their licenses and notices remain separate from the MIT-licensed ClipNest application. Review and preserve each third-party license when redistributing.

## Legal

Use only content you own, have permission to save, or that the platform explicitly makes available for download. Respect YouTube's terms, copyright, and content-owner rights. ClipNest does not implement DRM circumvention, authentication bypass, or paid-access bypass.


## Playlist selection and partial sections

- Playlist preview shows the full ordered list, starts numbering at item 01, and selects every item by default. Users can select or deselect individual videos; the backend passes the chosen playlist indices to yt-dlp so unselected items are not downloaded.
- Changing the YouTube URL resets URL-specific choices (format/quality, partial range, chapter and playlist selections, playlist options, and the save folder back to the app's default download directory).
- Partial range inputs use a numeric HH:MM:SS mask and are validated against source duration in both the UI and Rust backend.
- When chapter metadata is available, the partial-download panel offers a chapter selector. Selected chapters are fetched as individual section jobs and saved as separate files with chapter numbering and sanitized chapter titles. A single chapter selection is supported; custom start/end range remains available.
- Partial range and chapter jobs use yt-dlp's --download-sections; the app does not intentionally fetch the entire source and trim it locally. yt-dlp reports transferred media bytes during progress. YouTube can throttle section requests independently of requested segment size, so a small segment may still take longer than expected; transfer-byte display helps diagnose this and does not include all protocol overhead.
- Completed file paths are captured with explicit UTF-8 output settings, then checked using the installed absolute FFprobe path. Validation checks stream presence and requested section duration; a validation/tooling error is distinct from an yt-dlp download failure.
- Long playlist preview timeout was raised to 180 seconds and the app avoids a second full metadata extraction for the playlist's first item.


## User settings, progress and performance

- Fragment-based media streams use a conservative four-way yt-dlp fragment concurrency setting; progressive HTTP streams ignore it. It can improve throughput where the source supports parallel fragments, but YouTube may still throttle requests.

- The Settings window is available beside the language and theme controls. It stores UI scale, theme, accent color, background color, and text color locally. Reset appearance restores the default dark palette and scale.
- Download tool repair/reinstallation (yt-dlp, Deno, FFmpeg and FFprobe) is included in Settings, with confirmation and progress feedback. Existing tools are retained if the staged update fails.
- Download progress uses yt-dlp's reported percentage and byte totals where available. When no trustworthy percentage is exposed, ClipNest shows an animated indeterminate bar instead of inventing a fixed 0% reading.
- Multi-chapter downloads report the number of completed output files against the selected chapter count while the current section is still being fetched. The app only reports 100% after validation and finalization.
- yt-dlp's video IDs remain in isolated staging filenames to prevent same-title playlist items from overwriting one another; the final user-visible filenames remove the trailing ID while preserving title, playlist numbering, and chapter numbering.
- Preview responses are cached in the frontend for five minutes, and full video metadata from a preview is cached in Rust for ten minutes to avoid an unnecessary second extraction before a partial/chapter download. Download requests still obtain fresh media URLs from yt-dlp itself.
- Partial/chapter format selection prefers a single progressive stream up to the chosen quality ceiling before falling back to adaptive video/audio streams. This can reduce unnecessary stream merging and data transfer, but it is not a guarantee against YouTube/CDN range-request overfetch or throttling. Validate actual network usage on Windows with a clean adapter baseline and compare full-video versus partial/chapter runs.
- Clicking Browse in the completion dialog opens the output folder and closes the dialog on success; if Explorer launch fails, the dialog remains available and the error is surfaced.
