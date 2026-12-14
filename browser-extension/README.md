# ClipNest Browser Downloader — Personal-use MVP

Chrome Manifest V3 extension: current YouTube tab URL, Video/MP3, actual available resolutions, local download progress and save to the Windows user's Downloads folder. Media requests stay on the user's PC; there is no ClipNest cloud API.

## Setup
1. Install and open ClipNest Desktop; use Install tools once to provision yt-dlp, FFmpeg, FFprobe and Deno in the app's local data \`tools\` folder.
2. In Chrome, open \`chrome://extensions\`, enable Developer mode, choose Load unpacked, and select this folder.
3. Download the Windows Native Host artifact from GitHub Actions, extract it, and place \`clipnest_native_host.exe\` beside \`install-native-host.ps1\`.
4. Run the setup PowerShell script and enter the 32-character extension ID shown by Chrome.
5. Restart Chrome, open a YouTube video, click ClipNest, select Video/MP3 and quality, then Download.

## Registration
The script writes a per-user native host manifest and registry key at \`HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\com.ragheb.clipnest.browser\`. No administrator rights are required. Uninstall with the included script.

## Safety and scope
Host accepts only fixed preview/download actions, supported YouTube hostnames and known quality labels; it does not accept arbitrary commands, executable paths or output folders. Native Messaging is length-framed and capped at 1 MiB. This is a personal-use unpacked extension, not store-ready distribution. YouTube terms and rights restrictions still apply.

## Limitation
ClipNest Desktop tools must be installed once before using the extension. The native host uses those local binaries without requiring the desktop window to stay open. This MVP does not include playlists, chapters, snippets, captions, custom folders or queue UI.
