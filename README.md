# YouTube Downloader

A small Windows desktop GUI for downloading content you own or are otherwise authorized to save. The interface is in Arabic and uses Python's standard Tkinter library.

## Features
- Paste a video URL and choose a quality.
- Best available quality, 1080p, 720p, 480p, 360p, or audio-only MP3.
- Choose the output folder.
- Automatic video title/channel/duration/thumbnail preview after pasting a URL.\n- Dedicated clipboard paste button and Ctrl+V/Shift+Insert support, independent of the active keyboard layout.\n- Progress, speed, ETA, and operation log.
- Background download thread keeps the interface responsive.
- Uses [yt-dlp](https://github.com/yt-dlp/yt-dlp), an open-source downloader. No paid service, account, or API key is required by this application.

## Windows EXE
GitHub Actions builds a standalone `YouTubeDownloader.exe` on pushes to `main`, when manually dispatched, and when a version tag is pushed.

1. Open the **Actions** tab.
2. Select **Build Windows EXE** and click **Run workflow**, or push a `v1.0.0` tag.
3. Download `YouTubeDownloader.exe` from the run's **Artifacts** section. Tagged builds are also attached to a GitHub Release.

## Run from source
Requires Python 3.10 or newer.

```powershell
py -m venv .venv
.venv\Scripts\activate
python -m pip install -r requirements.txt
python youtube_downloader.py
```

To build locally on Windows:

```powershell
pyinstaller --noconfirm --clean --onefile --windowed --name YouTubeDownloader youtube_downloader.py
```

The executable will be in `dist/YouTubeDownloader.exe`. The Windows workflow also logs the resulting file size.

## FFmpeg
The Windows GitHub Actions build downloads the FFmpeg essentials package, bundles FFmpeg and FFprobe inside the EXE, and uses UPX compression to reduce the executable size. The exact size depends on the dependency versions used in each build. MP3 extraction and audio/video merging should therefore work without separately installing FFmpeg or adding it to PATH. When running from source, FFmpeg should be installed and available on PATH.

The bundled FFmpeg build is from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) and is a GPL build. FFmpeg is a separate third-party component; its license and source information are available in the FFmpeg project and build repository.

## Important legal note
You are responsible for complying with YouTube's Terms of Service, copyright law, and the rights of content owners. Use this software only for content you own, content for which you have permission, or content that the platform explicitly makes available for download. This project does not bypass DRM, authentication, or paid access controls.

## License
The application code in this repository is MIT licensed. yt-dlp is a separate third-party dependency under its own license; see the [yt-dlp project](https://github.com/yt-dlp/yt-dlp) for details.
