# ClipNest v2 — lightweight Windows downloader

ClipNest v2 is a separate rewrite of the original Python/Tkinter app. The legacy implementation remains in `youtube_downloader.py` while v2 is developed and verified on the `tauri-v2-rewrite` branch.

## Technology decision

- **Rust + Tauri 2** for the native Windows shell and process orchestration.
- **React + TypeScript** for a modern, responsive, bilingual (English/Arabic RTL) interface.
- **System WebView2** for UI rendering; Chromium is not bundled into the application.
- **yt-dlp** as a separately bundled, updatable downloader executable.
- **FFmpeg/FFprobe** installed on demand for merging separate video/audio streams and MP3 extraction.

The frontend cannot execute arbitrary shell commands. It can invoke only the narrowly scoped Rust commands registered by the app. URL validation, process argument construction, download folder selection, and cancellation are handled in Rust. No API keys or remote font/CDN dependencies are required by the UI. The installer does not embed yt-dlp or FFmpeg; on first run, the app downloads them to the user's local app-data tools folder and verifies SHA-256 checksums before use. This keeps the installer small while requiring a one-time internet connection for tool setup.

## UX

- Select **Single video** or **Playlist** before entering a URL.
- The layout uses conditional sections, not tabs.
- Playlist metadata is requested in flat mode to avoid resolving every playlist item before the preview appears. The first item is then resolved separately for the hero preview.
- Playlist items and total sizes are shown as approximate estimates. Playlist size estimates use available duration/bitrate metadata; they are not guaranteed exact sizes.
- English and Arabic switch from the globe control. Arabic uses RTL layout.
- Completion offers Browse downloaded files or OK.

## Build on Windows

Requirements: Node.js 20+, Rust stable/MSVC toolchain, Visual Studio C++ Build Tools, and NSIS.

The GitHub Actions workflow prepares the tool binaries, generates the app icon, runs TypeScript/Rust checks, and creates a Windows NSIS installer. It reports the main app and installer sizes:

```powershell
npm install
npx tauri icon assets/clipnest.svg
npm run build
npx tauri build --bundles nsis
```

The workflow also reports the main application EXE and installer sizes. The application EXE and installer intentionally exclude large third-party media tools. First-run setup downloads the official yt-dlp Windows release with its release checksum file, plus Gyan.dev's FFmpeg essentials archive and matching SHA-256 file. The app verifies each archive/binary before accepting it.

## Third-party tools

Builds download yt-dlp from its official GitHub releases and FFmpeg essentials from Gyan.dev. Their licenses and notices remain separate from the MIT-licensed ClipNest application. Review and preserve each third-party license when redistributing.

## Legal

Use only content you own, have permission to save, or that the platform explicitly makes available for download. Respect YouTube's terms, copyright, and content-owner rights. ClipNest does not implement DRM circumvention, authentication bypass, or paid-access bypass.
