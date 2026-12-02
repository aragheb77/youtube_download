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
- Playlist metadata is requested in flat mode to avoid resolving every playlist item before the preview appears. The first item is then resolved separately for the hero preview.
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

Builds download yt-dlp and Deno from their official GitHub releases and FFmpeg essentials from Gyan.dev. Their licenses and notices remain separate from the MIT-licensed ClipNest application. Review and preserve each third-party license when redistributing.

## Legal

Use only content you own, have permission to save, or that the platform explicitly makes available for download. Respect YouTube's terms, copyright, and content-owner rights. ClipNest does not implement DRM circumvention, authentication bypass, or paid-access bypass.
