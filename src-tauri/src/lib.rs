mod external_platforms;
mod audio_language;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet}, path::PathBuf, process::Stdio, sync::{atomic::{AtomicBool, Ordering}, Mutex}, time::{Duration, Instant}};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{fs::File, io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::Command, time::timeout};

#[derive(Default)]
pub struct DownloadState { pid: Mutex<Option<u32>>, cancelled: AtomicBool, paused: AtomicBool }

#[derive(Default)]
pub struct MetadataCache { entries: Mutex<HashMap<String, (Instant, Value)>> }


#[derive(Default)]
pub struct DownloadHistory;

fn download_history_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("download-history.json"))
}

fn download_fingerprint(request: &DownloadRequest) -> Result<String, String> {
    let identity = json!({
        "url": request.url.trim(),
        "mode": request.mode,
        "quality": request.quality,
        "audioFormatId": request.audio_format_id,
        "playlistFolder": request.playlist_folder,
        "numbering": request.numbering,
        "startSeconds": request.start_seconds,
        "endSeconds": request.end_seconds,
        "playlistItems": request.selected_playlist_items,
        "chapters": request.selected_chapters.iter().map(|c| c.index).collect::<Vec<_>>()
    });
    let bytes = serde_json::to_vec(&identity).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn read_download_history(path: &PathBuf) -> Result<HashMap<String, Vec<String>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Download history is unreadable; refusing to bypass duplicate protection: {e}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(format!("Could not read download history: {error}")),
    }
}

fn write_download_history(path: &PathBuf, history: &HashMap<String, Vec<String>>) -> Result<(), String> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).map_err(|e| format!("Could not create download history directory: {e}"))?; }
    let bytes = serde_json::to_vec_pretty(history).map_err(|e| e.to_string())?;
    let staged = path.with_extension("json.staged");
    let backup = path.with_extension("json.backup");
    std::fs::write(&staged, bytes).map_err(|e| format!("Could not stage download history: {e}"))?;
    if path.exists() {
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(path, &backup).map_err(|e| format!("Could not preserve download history: {e}"))?;
    }
    if let Err(error) = std::fs::rename(&staged, path) {
        if backup.exists() { let _ = std::fs::rename(&backup, path); }
        let _ = std::fs::remove_file(&staged);
        return Err(format!("Could not save download history: {error}"));
    }
    let _ = std::fs::remove_file(backup);
    Ok(())
}

fn duplicate_download(app: &AppHandle, request: &DownloadRequest) -> Result<Option<Vec<String>>, String> {
    if request.force_redownload { return Ok(None); }
    let key = download_fingerprint(request)?;
    let path = download_history_path(app)?;
    let mut history = read_download_history(&path)?;
    if let Some(files) = history.get(&key) {
        let existing: Vec<String> = files.iter().filter(|file| PathBuf::from(file.as_str()).is_file()).cloned().collect();
        if !existing.is_empty() && existing.len() == files.len() {
            return Ok(Some(existing));
        }
        history.remove(&key);
        write_download_history(&path, &history)?;
    }
    Ok(None)
}

pub fn record_download(app: &AppHandle, request: &DownloadRequest, files: &[String]) -> Result<(), String> {
    let key = download_fingerprint(request)?;
    let path = download_history_path(app)?;
    let mut history = read_download_history(&path)?;
    let recorded = history.entry(key).or_default();
    for file in files { if !recorded.contains(file) { recorded.push(file.clone()); } }
    write_download_history(&path, &history)
}

#[tauri::command]
fn check_download_duplicate(app: AppHandle, request: DownloadRequest) -> Result<Option<Vec<String>>, String> {
    duplicate_download(&app, &request)
}

fn cached_metadata(cache: &MetadataCache, url: &str) -> Option<Value> {
    cache.entries.lock().ok()?.get(url.trim())
        .filter(|(created, _)| created.elapsed() < Duration::from_secs(600))
        .map(|(_, value)| value.clone())
}

#[derive(Serialize)]
pub struct PlaylistItem { id: String, index: usize, title: String, duration: Option<f64>, url: String }
#[derive(Serialize, Clone)]
pub struct Chapter { index: usize, title: String, start_seconds: f64, end_seconds: f64 }
#[derive(Deserialize, Serialize, Clone)]
pub struct ChapterSelection { index: usize }
#[derive(Serialize)]
pub struct PreviewResult {
    title: String, channel: String, duration: Option<f64>, thumbnail: Option<String>,
    is_playlist: bool, playlist_title: Option<String>, playlist_count: usize,
    entries: Vec<PlaylistItem>, chapters: Vec<Chapter>, sizes: Value, video_url: String,
    qualities: Vec<String>, partial_download_supported: bool, chapters_download_supported: bool,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    queue_id: String, url: String, mode: String, quality: String, folder: String,
    playlist_folder: bool, numbering: bool,
    start_seconds: Option<f64>, end_seconds: Option<f64>,
    #[serde(default)] selected_playlist_items: Vec<usize>,
    #[serde(default)] selected_chapters: Vec<ChapterSelection>,
    #[serde(default)] force_redownload: bool,
    #[serde(default)] audio_format_id: Option<String>,
}

#[cfg(windows)]
fn hide_console(cmd: &mut Command) { cmd.creation_flags(0x08000000); }
#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

fn executable_version(path: &PathBuf, version_flag: &str) -> Option<String> {
    let mut cmd = std::process::Command::new(path);
    cmd.arg(version_flag);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() { return None; }
    let version_text = if output.stdout.is_empty() {
        String::from_utf8_lossy(&output.stderr).into_owned()
    } else {
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    version_text.lines().next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn tools_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("tools"))
}
fn tool_path(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let installed = tools_dir(app)?.join(name);
    if installed.is_file() { return Ok(installed); }
    let base = app.path().resource_dir().map_err(|e| e.to_string())?;
    let cwd = std::env::current_dir().unwrap_or_default();
    for p in [base.join(name), base.join("resources").join(name), base.join("tools").join(name), cwd.join("tools").join(name), cwd.join("src-tauri").join("tools").join(name)] {
        if p.is_file() { return Ok(p); }
    }
    Err("Required download tools are not installed. Use the Install tools action first.".into())
}
async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    client.get(url).send().await.map_err(|e| format!("Request failed: {e}"))?
        .error_for_status().map_err(|e| format!("Download server returned an error: {e}"))?
        .text().await.map_err(|e| e.to_string())
}
fn expected_hash(checksums: &str, filename: &str) -> Result<String, String> {
    checksums.lines().find(|line| line.trim_end().ends_with(filename))
        .and_then(|line| line.split_whitespace().next())
        .map(|hash| hash.to_ascii_lowercase())
        .ok_or_else(|| format!("No SHA-256 checksum found for {filename}"))
}
fn parse_sha256(checksum_text: &str) -> Result<String, String> {
    checksum_text.split_whitespace()
        .map(|part| part.trim_matches(|ch: char| !ch.is_ascii_hexdigit()))
        .find(|part| part.len() == 64 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(|hash| hash.to_ascii_lowercase())
        .ok_or_else(|| "A valid 64-character SHA-256 checksum was not found.".into())
}
async fn atomic_replace_file(staged: &PathBuf, destination: &PathBuf) -> Result<(), String> {
    let name = destination.file_name().and_then(|n| n.to_str()).ok_or("Invalid destination filename")?;
    let backup = destination.with_file_name(format!("{name}.backup"));
    let had_previous = tokio::fs::metadata(destination).await.is_ok();
    if !had_previous && tokio::fs::metadata(&backup).await.is_ok() {
        // Recover a previous version if the app was interrupted between the
        // backup rename and activation of the staged executable.
        tokio::fs::rename(&backup, destination).await
            .map_err(|e| format!("Could not recover the previous {}: {e}", name))?;
    } else if had_previous {
        let _ = tokio::fs::remove_file(&backup).await;
    }
    let had_previous = tokio::fs::metadata(destination).await.is_ok();
    if had_previous {
        tokio::fs::rename(destination, &backup).await
            .map_err(|e| format!("Could not preserve the existing {}: {e}", name))?;
    }
    if let Err(error) = tokio::fs::rename(staged, destination).await {
        if had_previous {
            let _ = tokio::fs::rename(&backup, destination).await;
        }
        return Err(format!("Could not activate the verified {}: {error}", name));
    }
    if had_previous { let _ = tokio::fs::remove_file(backup).await; }
    Ok(())
}
async fn atomic_copy_file(source: &PathBuf, destination: &PathBuf) -> Result<(), String> {
    let name = destination.file_name().and_then(|n| n.to_str()).ok_or("Invalid destination filename")?;
    let staged = destination.with_file_name(format!("{name}.{}.staged", std::process::id()));
    tokio::fs::copy(source, &staged).await.map_err(|e| format!("Could not stage {}: {e}", name))?;
    atomic_replace_file(&staged, destination).await
}
async fn download_verified(app: &AppHandle, client: &reqwest::Client, url: &str, path: &PathBuf, expected: &str, stage: &str) -> Result<(), String> {
    let response = client.get(url).send().await.map_err(|e| format!("Download failed: {e}"))?
        .error_for_status().map_err(|e| format!("Download server returned an error: {e}"))?;
    let total = response.content_length().unwrap_or(0);
    let mut stream = response.bytes_stream();
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("Invalid download filename")?;
    let staged = path.with_file_name(format!("{name}.{}.part", std::process::id()));
    let mut file = File::create(&staged).await.map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0_u64;
    while let Some(chunk) = stream.next().await {
        let bytes = match chunk {
            Ok(bytes) => bytes,
            Err(error) => {
                drop(file);
                let _ = tokio::fs::remove_file(&staged).await;
                return Err(format!("Download interrupted: {error}"));
            }
        };
        if let Err(error) = file.write_all(&bytes).await {
            drop(file);
            let _ = tokio::fs::remove_file(&staged).await;
            return Err(format!("Could not write downloaded {stage}: {error}"));
        }
        hasher.update(&bytes);
        downloaded += bytes.len() as u64;
        let percent = if total > 0 { downloaded as f64 * 100.0 / total as f64 } else { 0.0 };
        let _ = app.emit("tools-progress", json!({"stage":stage,"percent":percent,"downloaded":downloaded,"total":total}));
    }
    if let Err(error) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&staged).await;
        return Err(format!("Could not flush downloaded {stage}: {error}"));
    }
    drop(file);
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected {
        let _ = tokio::fs::remove_file(&staged).await;
        return Err(format!("SHA-256 verification failed for {stage}. The existing installed file was preserved."));
    }
    atomic_replace_file(&staged, path).await
}
fn find_file_recursive(root: &PathBuf, filename: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(filename)) {
            return Some(path);
        }
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, filename) { return Some(found); }
        }
    }
    None
}
#[tauri::command]
fn tools_status(app: AppHandle) -> Result<bool, String> {
    let dir = tools_dir(&app)?;
    Ok(executable_version(&dir.join("yt-dlp.exe"), "--version").is_some()
        && executable_version(&dir.join("ffmpeg.exe"), "-version").is_some()
        && executable_version(&dir.join("ffprobe.exe"), "-version").is_some()
        && executable_version(&dir.join("deno.exe"), "--version").is_some())
}
#[tauri::command]
async fn install_tools(app: AppHandle, force: bool) -> Result<(), String> {
    let dir = tools_dir(&app)?;
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder().user_agent("ClipNest/2.0").timeout(Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
    let release: Value = client.get("https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest")
        .send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?
        .json().await.map_err(|e| format!("Could not read yt-dlp release metadata: {e}"))?;
    let tag = release.get("tag_name").and_then(Value::as_str).ok_or("yt-dlp release tag missing")?;
    let base = format!("https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/{tag}");
    let yt_path = dir.join("yt-dlp.exe");
    let yt_current = executable_version(&yt_path, "--version").unwrap_or_default();
    if force || yt_current.trim() != tag {
        let sums = fetch_text(&client, &format!("{base}/SHA2-256SUMS")).await?;
        let yt_hash = expected_hash(&sums, "yt-dlp.exe")?;
        download_verified(&app, &client, &format!("{base}/yt-dlp.exe"), &yt_path, &yt_hash, "yt-dlp").await?;
    }

    let ff_version = fetch_text(&client, "https://www.gyan.dev/ffmpeg/builds/release-version").await?.trim().to_string();
    if ff_version.is_empty() || !ff_version.chars().all(|c| c.is_ascii_digit() || c == '.') { return Err("FFmpeg version metadata was invalid.".into()); }
    let ff_filename = format!("ffmpeg-{ff_version}-essentials_build.7z");
    let ff_base = "https://www.gyan.dev/ffmpeg/builds/packages";
    let ff_url = format!("{ff_base}/{ff_filename}");
    let ffmpeg_path = dir.join("ffmpeg.exe");
    let ffprobe_path = dir.join("ffprobe.exe");
    let ff_current = executable_version(&ffmpeg_path, "-version").unwrap_or_default();
    let probe_current = executable_version(&ffprobe_path, "-version").unwrap_or_default();
    if force || !ff_current.contains(&ff_version) || !probe_current.contains(&ff_version) {
        let ff_sums = fetch_text(&client, &format!("{ff_url}.sha256")).await?;
        let ff_hash = ff_sums.split_whitespace().next().ok_or("FFmpeg checksum is missing")?.to_ascii_lowercase();
        let archive = dir.join("ffmpeg-essentials.7z");
        download_verified(&app, &client, &ff_url, &archive, &ff_hash, "FFmpeg archive").await?;
        let _ = app.emit("tools-progress", json!({"stage":"Extracting FFmpeg","percent":0.0}));
        let extract_dir = dir.join("ffmpeg-extract");
        let _ = tokio::fs::remove_dir_all(&extract_dir).await;
        let archive_for_worker = archive.clone();
        let extract_for_worker = extract_dir.clone();
        tokio::task::spawn_blocking(move || sevenz_rust::decompress_file(&archive_for_worker, &extract_for_worker).map_err(|e| e.to_string()))
            .await.map_err(|e| format!("FFmpeg extraction task failed: {e}"))??;
        let ffmpeg_source = find_file_recursive(&extract_dir, "ffmpeg.exe")
            .ok_or("Verified FFmpeg archive did not contain ffmpeg.exe")?;
        let ffmpeg_bin = ffmpeg_source.parent().ok_or("FFmpeg executable directory is missing")?.to_path_buf();
        for name in ["ffmpeg.exe", "ffprobe.exe"] {
            let source = ffmpeg_bin.join(name);
            if !source.is_file() {
                return Err(format!("Verified FFmpeg archive did not contain {name} beside ffmpeg.exe"));
            }
            atomic_copy_file(&source, &dir.join(name)).await?;
        }
        // Gyan's essentials package uses DLLs beside the executables. Keep
        // those runtime dependencies in the same directory as the tools.
        let mut entries = tokio::fs::read_dir(&ffmpeg_bin).await.map_err(|e| e.to_string())?;
        while let Some(entry) = entries.next_entry().await.map_err(|e| e.to_string())? {
            let source = entry.path();
            if source.is_file() && source.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("dll")) {
                let destination = dir.join(entry.file_name());
                atomic_copy_file(&source, &destination).await?;
            }
        }
        let _ = tokio::fs::remove_file(archive).await;
        let _ = tokio::fs::remove_dir_all(extract_dir).await;
    }
    // Add Deno: modern yt-dlp YouTube extraction requires a JS runtime.
    let deno_path = dir.join("deno.exe");
    let deno_release: Value = client.get("https://api.github.com/repos/denoland/deno/releases/latest")
        .send().await.map_err(|e| format!("Could not check Deno release: {e}"))?
        .error_for_status().map_err(|e| format!("Deno release server returned an error: {e}"))?
        .json().await.map_err(|e| format!("Could not read Deno release metadata: {e}"))?;
    let deno_tag = deno_release.get("tag_name").and_then(Value::as_str).ok_or("Deno release tag missing")?;
    let deno_current = executable_version(&deno_path, "--version").unwrap_or_default();
    let deno_current_version = deno_current.split_whitespace().nth(1).unwrap_or("");
    if force || deno_current_version != deno_tag.trim_start_matches('v') {
        let release = &deno_release;
        let tag = deno_tag;
        let asset_name = "deno-x86_64-pc-windows-msvc.zip";
        let asset = release.get("assets").and_then(Value::as_array)
            .and_then(|items| items.iter().find(|a| a.get("name").and_then(Value::as_str) == Some(asset_name)))
            .ok_or("Deno Windows x64 release asset missing")?;
        let asset_url = asset.get("browser_download_url").and_then(Value::as_str).ok_or("Deno download URL missing")?;
        let checksum_url = format!("https://github.com/denoland/deno/releases/download/{tag}/{asset_name}.sha256sum");
        let checksum = fetch_text(&client, &checksum_url).await?;
        let hash = parse_sha256(&checksum)?;
        let archive = dir.join("deno-win-x64.zip");
        download_verified(&app, &client, asset_url, &archive, &hash, "Deno runtime").await?;
        let archive_copy = archive.clone();
        let destination = deno_path.clone();
        let staged_deno = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(archive_copy).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
            let mut source = zip.by_name("deno.exe").map_err(|e| e.to_string())?;
            let staged = destination.with_file_name(format!("deno.exe.{}.staged", std::process::id()));
            let mut target = std::fs::File::create(&staged).map_err(|e| e.to_string())?;
            std::io::copy(&mut source, &mut target).map_err(|e| e.to_string())?;
            target.sync_all().map_err(|e| e.to_string())?;
            Ok::<PathBuf, String>(staged)
        }).await.map_err(|e| format!("Deno extraction task failed: {e}"))??;
        atomic_replace_file(&staged_deno, &deno_path).await?;
        let _ = tokio::fs::remove_file(archive).await;
        if executable_version(&deno_path, "--version").is_none() {
            return Err("Deno installation failed its executable check.".into());
        }
    }
    let _ = app.emit("tools-installed", true);
    Ok(())
}
fn validate_partial_range(start: Option<f64>, end: Option<f64>, duration: Option<f64>, playlist: bool) -> Result<(), String> {
    if start.is_none() && end.is_none() { return Ok(()); }
    if playlist { return Err("Partial download is available for single videos only.".into()); }
    let (Some(start), Some(end)) = (start, end) else {
        return Err("Enter both the start and end times for a partial download.".into());
    };
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
        return Err("The partial download range is invalid. End time must be after start time.".into());
    }
    let duration = duration.ok_or("Could not verify the video duration for partial download.")?;
    if !duration.is_finite() || duration <= 0.0 || end > duration {
        return Err(format!("The end time must not exceed the video duration ({duration:.1} seconds)."));
    }
    Ok(())
}
fn supports_partial_download(video: &Value, ffmpeg_available: bool) -> bool {
    ffmpeg_available
        && video.get("duration").and_then(Value::as_f64).is_some_and(|d| d > 1.0)
        && video.get("formats").and_then(Value::as_array).is_some_and(|formats| formats.iter().any(|f| {
            let protocol = f.get("protocol").and_then(Value::as_str).unwrap_or("");
            let url_ok = f.get("url").and_then(Value::as_str).is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"));
            let has_media = f.get("vcodec").and_then(Value::as_str).is_some_and(|v| v != "none")
                || f.get("acodec").and_then(Value::as_str).is_some_and(|a| a != "none");
            url_ok && has_media && matches!(protocol, "http" | "https")
        }))
}
fn supports_chapter_download(video: &Value, ffmpeg_available: bool) -> bool {
    ffmpeg_available
        && video.get("duration").and_then(Value::as_f64).is_some_and(|duration| duration > 1.0)
        && !chapters_from_metadata(video).is_empty()
}

fn chapters_from_metadata(info: &Value) -> Vec<Chapter> {
    let raw = info.get("chapters").and_then(Value::as_array).cloned().unwrap_or_default();
    let duration = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    raw.iter().enumerate().filter_map(|(i, chapter)| {
        let start = chapter.get("start_time").and_then(Value::as_f64)?;
        let end = chapter.get("end_time").and_then(Value::as_f64)
            .or_else(|| raw.get(i + 1).and_then(|next| next.get("start_time")).and_then(Value::as_f64))
            .unwrap_or(duration);
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start { return None; }
        Some(Chapter { index: i + 1, title: chapter.get("title").and_then(Value::as_str).unwrap_or("Chapter").to_string(), start_seconds: start, end_seconds: end })
    }).collect()
}
#[cfg(test)]
fn youtube_id_from_url(url: &str) -> String {
    if let Some(id) = url.split("v=").nth(1) { return id.split(['&', '#']).next().unwrap_or("video").to_string(); }
    for marker in ["youtu.be/", "/shorts/", "/embed/"] {
        if let Some(rest) = url.split(marker).nth(1) { return rest.split(['?', '&', '#', '/']).next().unwrap_or("video").to_string(); }
    }
    "video".to_string()
}
fn format_time_label(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    format!("{hours:02}.{minutes:02}.{seconds:02}")
}
fn safe_filename_component(value: &str, max_chars: usize) -> String {
    let cleaned: String = value.chars().map(|ch| if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '-' } else { ch }).collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let result: String = trimmed.chars().take(max_chars).collect();
    if result.is_empty() { "Chapter".to_string() } else { result }
}
async fn run_ytdlp_command(app: &AppHandle, state: &DownloadState, mut cmd: Command, chapter_total: usize, progress_dir: PathBuf) -> Result<(bool, Vec<String>), String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("Could not start downloader: {e}"))?;
    *state.pid.lock().map_err(|_| "Process state is unavailable.")? = child.id();
    let stdout = child.stdout.take().ok_or("Missing process stdout")?;
    let stderr = child.stderr.take().ok_or("Missing process stderr")?;
    let app_out = app.clone();
    let out_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stdout); let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer).await {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buffer).trim_end_matches(|ch| ch == '\r' || ch == '\n').to_string();
                    emit_output(&app_out, &line);
                }
                Err(error) => { let _ = app_out.emit("download-log", format!("stdout reader error: {error}")); break; }
            }
        }
    });
    let app_err = app.clone();
    let err_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr); let mut captured = Vec::new(); let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer).await {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buffer).trim_end().to_string();
                    if !line.trim().is_empty() { if captured.len() >= 100 { captured.remove(0); } captured.push(line.clone()); }
                    emit_output(&app_err, &line);
                }
                Err(error) => { captured.push(format!("stderr read error: {error}")); break; }
            }
        }
        captured
    });
    let status_result = if chapter_total > 0 {
        let mut reported = 0usize;
        loop {
            tokio::select! {
                result = child.wait() => break result,
                _ = tokio::time::sleep(Duration::from_millis(400)) => {
                    let completed = collect_media_files(&progress_dir).map(|files| files.len()).unwrap_or(0).min(chapter_total);
                    if completed > reported {
                        reported = completed;
                        let percent = (completed as f64 * 100.0 / chapter_total as f64).min(99.0);
                        let stage = if completed == chapter_total { format!("All {} selected chapters downloaded; validating next", chapter_total) } else { format!("Downloading Chapter {} of {}; {} completed", (completed + 1).min(chapter_total), chapter_total, completed) };
                        let _ = app.emit("download-progress", json!({"percent":percent,"progressKnown":false,"speed":"","eta":"","downloadedBytes":0,"completedChapters":completed,"totalChapters":chapter_total,"stage":stage}));
                    }
                }
            }
        }
    } else { child.wait().await };
    let status = status_result.map_err(|e| format!("Could not wait for yt-dlp: {e}"))?;
    let _ = out_task.await; let error_lines = err_task.await.unwrap_or_default();
    *state.pid.lock().map_err(|_| "Process state is unavailable.")? = None;
    Ok((status.success(), error_lines))
}
fn validate_url(url: &str) -> Result<(), String> {
    let u = url.trim().to_lowercase();
    if u.starts_with("https://www.youtube.com/") || u.starts_with("https://youtube.com/")
        || u.starts_with("https://m.youtube.com/") || u.starts_with("https://youtu.be/")
        || u.starts_with("https://music.youtube.com/") { Ok(()) }
    else { Err("Please enter a valid YouTube URL.".into()) }
}
async fn json_from_yt(app: &AppHandle, url: &str, playlist: bool) -> Result<Value, String> {
    let exe = tool_path(app, "yt-dlp.exe")?;
    let mut cmd = Command::new(exe);
    hide_console(&mut cmd);
    cmd.args(["--dump-single-json", "--skip-download", "--no-warnings", "--no-progress", "--ignore-errors", "--encoding", "UTF-8"]);
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    let deno = tool_path(app, "deno.exe")?;
    cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    cmd.arg("--remote-components").arg("ejs:github");
    if playlist { cmd.arg("--flat-playlist"); } else { cmd.arg("--no-playlist"); }
    cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let output = timeout(Duration::from_secs(300), cmd.output()).await
        .map_err(|_| "Preview timed out after 5 minutes. YouTube metadata is taking unusually long; check the connection or try again later.".to_string())?
        .map_err(|e| format!("Could not start yt-dlp: {e}"))?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().rev().find(|l| l.trim_start().starts_with('{'))
        .ok_or_else(|| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
    serde_json::from_str(line).map_err(|e| format!("Invalid metadata response: {e}"))
}
fn playlist_index(entry: &Value, fallback: usize) -> usize {
    entry.get("playlist_index").and_then(Value::as_u64).map(|v| v as usize).filter(|v| *v > 0).unwrap_or(fallback)
}
fn video_url(entry: &Value) -> String {
    for key in ["webpage_url", "original_url", "url"] {
        if let Some(v) = entry.get(key).and_then(Value::as_str) {
            if v.starts_with("http") { return v.to_string(); }
        }
    }
    if let Some(id) = entry.get("id").and_then(Value::as_str) {
        return format!("https://www.youtube.com/watch?v={id}");
    }
    String::new()
}
fn quality_height_cap(quality: &str) -> Option<u32> {
    quality.strip_suffix('p')?.parse::<u32>().ok().filter(|height| *height > 0)
}
fn video_format_selector(quality: &str) -> String {
    let cap = quality_height_cap(quality).map(|height| format!("[height<={height}]")).unwrap_or_default();
    // Prefer TV-friendly H.264/AAC MP4 streams when YouTube exposes them.
    // The quality ceiling comes from the exact resolutions available in preview.
    format!("bestvideo[ext=mp4][vcodec^=avc1]{cap}+bestaudio[ext=m4a][acodec^=mp4a]/best[ext=mp4][vcodec^=avc1][acodec^=mp4a]{cap}/bestvideo{cap}+bestaudio/best{cap}/bestvideo+bestaudio/best")
}
fn section_format_selector(quality: &str) -> String {
    // Prefer a progressive, TV-friendly H.264/AAC MP4 for ranged downloads,
    // then adaptive compatible streams, with the requested resolution ceiling.
    let cap = quality_height_cap(quality).map(|height| format!("[height<={height}]" )).unwrap_or_default();
    format!("best[ext=mp4][vcodec^=avc1][acodec^=mp4a]{cap}/bestvideo[ext=mp4][vcodec^=avc1]{cap}+bestaudio[ext=m4a][acodec^=mp4a]/best{cap}/bestvideo+bestaudio/best")
}
fn available_quality_options(info: &Value) -> Vec<String> {
    let mut heights: Vec<u32> = info.get("formats").and_then(Value::as_array).into_iter().flatten()
        .filter(|format| format.get("vcodec").and_then(Value::as_str).is_some_and(|codec| codec != "none"))
        .filter_map(|format| format.get("height").and_then(Value::as_u64).map(|height| height as u32))
        .filter(|height| *height > 0).collect();
    heights.sort_unstable();
    heights.dedup();
    let mut options = vec!["Best".to_string()];
    options.extend(heights.into_iter().map(|height| format!("{height}p")));
    options.push("MP3".to_string());
    options
}
fn size_from_format(f: &Value, duration: f64) -> Option<f64> {
    f.get("filesize").or_else(|| f.get("filesize_approx")).and_then(Value::as_f64)
        .or_else(|| f.get("tbr").or_else(|| f.get("abr")).and_then(Value::as_f64).filter(|b| *b > 0.0)
            .map(|kbps| duration * kbps * 1000.0 / 8.0))
}
fn estimate_sizes(info: &Value, entries: &[Value]) -> Value {
    let formats = info.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();
    let duration = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let total_duration: f64 = if entries.is_empty() { duration } else {
        entries.iter().map(|entry| entry.get("duration").and_then(Value::as_f64).unwrap_or(0.0)).sum()
    };
    let mut heights: Vec<i64> = formats.iter()
        .filter(|format| format.get("vcodec").and_then(Value::as_str).is_some_and(|codec| codec != "none"))
        .filter_map(|format| format.get("height").and_then(Value::as_i64))
        .filter(|height| *height > 0).collect();
    heights.sort_unstable();
    heights.dedup();
    let mut profiles: Vec<(String, i64, f64)> = vec![("Best".to_string(), i64::MAX, 4500.0)];
    profiles.extend(heights.into_iter().map(|height| {
        let fallback = match height {
            0..=360 => 700.0,
            361..=480 => 1000.0,
            481..=720 => 1800.0,
            721..=1080 => 3200.0,
            _ => 4500.0,
        };
        (format!("{height}p"), height, fallback)
    }));
    let mut sizes = serde_json::Map::new();
    for (label, cap, fallback) in profiles {
        let mut candidates: Vec<&Value> = formats.iter().filter(|format| {
            let codec = format.get("vcodec").and_then(Value::as_str).unwrap_or("none");
            let height = format.get("height").and_then(Value::as_i64).unwrap_or(0);
            codec != "none" && height > 0 && height <= cap
        }).collect();
        let compatible: Vec<&Value> = candidates.iter().copied().filter(|format| {
            format.get("ext").and_then(Value::as_str) == Some("mp4")
                && format.get("vcodec").and_then(Value::as_str).is_some_and(|codec| codec.starts_with("avc1"))
        }).collect();
        if !compatible.is_empty() { candidates = compatible; }
        candidates.sort_by_key(|format| format.get("height").and_then(Value::as_i64).unwrap_or(0));
        let selected = candidates.last().copied();
        let video_bitrate = selected.and_then(|format| format.get("tbr").and_then(Value::as_f64)).unwrap_or(fallback);
        let video_only = selected.is_some_and(|format| format.get("acodec").and_then(Value::as_str).unwrap_or("none") == "none");
        let audio_bitrate = formats.iter().filter(|format| {
            format.get("vcodec").and_then(Value::as_str).unwrap_or("none") == "none"
                && format.get("acodec").and_then(Value::as_str).unwrap_or("none").starts_with("mp4a")
        }).filter_map(|format| format.get("abr").and_then(Value::as_f64))
            .max_by(|a,b| a.total_cmp(b)).unwrap_or(160.0);
        let bitrate = video_bitrate + if video_only { audio_bitrate } else { 0.0 };
        let bytes = if total_duration > 0.0 { total_duration * bitrate * 1000.0 / 8.0 } else {
            selected.and_then(|format| size_from_format(format, duration)).unwrap_or(0.0)
        };
        sizes.insert(label, json!({"bytes": bytes as u64, "approximate": true}));
    }
    sizes.insert("MP3".into(), json!({"bytes": (total_duration * 192000.0 / 8.0) as u64, "approximate": true}));
    Value::Object(sizes)
}
#[tauri::command]
async fn preview(app: AppHandle, cache: State<'_, MetadataCache>, url: String, mode: String) -> Result<PreviewResult, String> {
    validate_url(&url)?;
    let want_list = mode == "playlist";
    let meta = json_from_yt(&app, &url, want_list).await?;
    if let Ok(mut entries) = cache.entries.lock() { entries.insert(url.trim().to_string(), (Instant::now(), meta.clone())); }
    let raw_entries = meta.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let is_playlist = want_list && !raw_entries.is_empty();
    let first_url = if is_playlist { video_url(&raw_entries[0]) } else { url.clone() };
    if first_url.is_empty() { return Err("Playlist has no playable first video.".into()); }
    // Flat playlist entries are enough to render a first-item preview.
    // Avoid a second extractor pass, which can cause unnecessary timeouts on long playlists.
    // Flat playlist metadata has durations/titles but no per-video formats.
    // Resolve only the first entry once so quality options and estimates are
    // based on real available formats instead of invented fixed labels/bitrates.
    let video = if is_playlist {
        let first_metadata = timeout(Duration::from_secs(45), json_from_yt(&app, &first_url, false)).await.ok().and_then(|result| result.ok()).unwrap_or_else(|| raw_entries[0].clone());
        if let Ok(mut entries) = cache.entries.lock() { entries.insert(first_url.trim().to_string(), (Instant::now(), first_metadata.clone())); }
        first_metadata
    } else { meta.clone() };
    let entries: Vec<PlaylistItem> = raw_entries.iter().enumerate().filter_map(|(i,e)| {
        // yt-dlp can return placeholder rows for unavailable/hidden playlist
        // entries. Never expose these rows as selectable download targets.
        let title = e.get("title").and_then(Value::as_str).map(str::trim).filter(|value| {
            !value.is_empty() && !value.eq_ignore_ascii_case("Untitled video")
        })?;
        let url = video_url(e);
        if url.is_empty() { return None; }
        let id = e.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        Some(PlaylistItem {
            id: if id.is_empty() { format!("entry-{i}") } else { id },
            // Keep yt-dlp's original playlist index; filtering must not renumber
            // the remaining entries because download selection uses these indices.
            index: playlist_index(e, i + 1),
            title: title.to_string(),
            duration: e.get("duration").and_then(Value::as_f64),
            url,
        })
    }).collect();
    let chapters = if is_playlist { Vec::new() } else { chapters_from_metadata(&video) };
    let sizes = estimate_sizes(&video, if want_list { &raw_entries } else { &[] });
    // Keep partial download conservative and share the same capability rule
    // with the command handler so the UI cannot bypass backend validation.
    let ffmpeg_available = tool_path(&app, "ffmpeg.exe").is_ok();
    let partial_download_supported = !is_playlist
        && supports_partial_download(&video, ffmpeg_available);
    let chapters_download_supported = !is_playlist
        && supports_chapter_download(&video, ffmpeg_available);
    Ok(PreviewResult {
        title: video.get("title").and_then(Value::as_str).unwrap_or("Video").to_string(),
        channel: video.get("channel").or_else(|| video.get("uploader")).and_then(Value::as_str).unwrap_or("").to_string(),
        duration: video.get("duration").and_then(Value::as_f64),
        thumbnail: video.get("thumbnail").and_then(Value::as_str).map(str::to_string),
        is_playlist, playlist_title: meta.get("title").and_then(Value::as_str).map(str::to_string),
        playlist_count: raw_entries.len(), entries, chapters, sizes, video_url: first_url,
        qualities: available_quality_options(&video), partial_download_supported, chapters_download_supported,
    })
}
#[tauri::command]
fn default_folder(app: AppHandle) -> String {
    app.path().download_dir().map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| std::env::var("USERPROFILE")
            .map(|p| PathBuf::from(p).join("Downloads").to_string_lossy().to_string())
            .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().to_string()))
}
#[cfg(windows)]
fn choose_folder_native(initial: &PathBuf) -> Result<Option<PathBuf>, String> {
    use windows::{
        core::{HSTRING, HRESULT},
        Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CoTaskMemFree,
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
            FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    };

    // A dedicated STA thread is required by the Windows Shell COM dialog.
    std::thread::spawn({
        let initial = initial.clone();
        move || unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()
                .map_err(|error| format!("Could not initialize Windows folder dialog COM: {error}"))?;
            let result = (|| -> windows::core::Result<Option<PathBuf>> {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                let options = dialog.GetOptions()?
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST;
                dialog.SetOptions(options)?;

                let initial_text = initial.to_string_lossy().to_string();
                let initial_item: IShellItem =
                    SHCreateItemFromParsingName(&HSTRING::from(initial_text.as_str()), None)?;
                dialog.SetFolder(&initial_item)?;

                // Fail closed: never show a dialog unless Windows confirms that
                // the requested initial folder is the folder currently assigned.
                let assigned_item = dialog.GetFolder()?;
                let assigned_name = assigned_item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let assigned_path = assigned_name.to_string()?;
                CoTaskMemFree(Some(assigned_name.0 as _));
                let expected = initial_text.trim_end_matches(['\\', '/']);
                let actual = assigned_path.trim_end_matches(['\\', '/']);
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(windows::core::Error::new(
                        HRESULT(0x80004005u32 as i32),
                        format!("Windows assigned folder '{assigned_path}' instead of requested folder '{initial_text}'."),
                    ));
                }

                // ERROR_CANCELLED is a normal user cancellation, not an app error.
                match dialog.Show(None) {
                    Ok(()) => {}
                    Err(error) if error.code().0 as u32 == 0x800704C7 => return Ok(None),
                    Err(error) => return Err(error),
                }
                let selected_item = dialog.GetResult()?;
                let selected_name = selected_item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let selected_path = selected_name.to_string()?;
                CoTaskMemFree(Some(selected_name.0 as _));
                Ok(Some(PathBuf::from(selected_path)))
            })();
            CoUninitialize();
            result.map_err(|error| format!("Windows folder picker failed: {error}"))
        }
    })
    .join()
    .map_err(|_| "Windows folder picker thread panicked.".to_string())?
}

#[tauri::command]
fn choose_folder(current_folder: String) -> Result<Option<String>, String> {
    let current = PathBuf::from(&current_folder);
    let initial = if current.is_dir() { current } else {
        std::env::var("USERPROFILE").map(|profile| PathBuf::from(profile).join("Downloads")).ok()
            .filter(|path| path.is_dir()).unwrap_or_else(std::env::temp_dir)
    };

    #[cfg(windows)]
    let result = choose_folder_native(&initial)?;
    #[cfg(not(windows))]
    let result = rfd::FileDialog::new()
        .set_title("Choose download folder")
        .set_directory(&initial)
        .pick_folder();

    Ok(result.map(|path| path.to_string_lossy().to_string()))
}
#[tauri::command]
async fn download(app: AppHandle, state: State<'_, DownloadState>, cache: State<'_, MetadataCache>, request: DownloadRequest) -> Result<Vec<String>, String> {
    validate_url(&request.url)?;
    if let Some(files) = duplicate_download(&app, &request)? {
        return Err(format!("This download is already completed. Existing file(s): {}. Change the quality or download section, or explicitly confirm re-download.", files.join("; ")));
    }
    let playlist = request.mode == "playlist";
    if playlist && !request.url.contains("list=") { return Err("This URL does not contain a playlist.".into()); }
    if playlist && request.selected_playlist_items.is_empty() { return Err("Select at least one playlist item to download.".into()); }
    if playlist && request.selected_playlist_items.iter().any(|index| *index == 0) { return Err("Playlist item indices must start at 1.".into()); }
    if !playlist && !request.selected_playlist_items.is_empty() { return Err("Playlist selections are not valid for a single video.".into()); }
    if !request.selected_chapters.is_empty() && (playlist || request.start_seconds.is_some() || request.end_seconds.is_some()) {
        return Err("Choose either playlist items, chapter downloads, or one custom time range—not multiple modes at once.".into());
    }
    let has_partial_range = request.start_seconds.is_some() || request.end_seconds.is_some();
    let mut selected_chapters = Vec::<Chapter>::new();
    let mut chapter_folder_name: Option<String> = None;
    if has_partial_range || !request.selected_chapters.is_empty() {
        let metadata = cached_metadata(&cache, &request.url).unwrap_or(json!({}));
        let metadata = if metadata.as_object().is_some_and(|object| !object.is_empty()) { metadata } else { json_from_yt(&app, &request.url, false).await? };
        if !request.selected_chapters.is_empty() {
            let video_title = metadata.get("title").and_then(Value::as_str).unwrap_or("Video");
            if request.playlist_folder { chapter_folder_name = Some(safe_filename_component(video_title, 120)); }
        }
        let ffmpeg_available = tool_path(&app, "ffmpeg.exe").is_ok();
        if has_partial_range {
            if !supports_partial_download(&metadata, ffmpeg_available) { return Err("Custom time-range download is not supported for this video source.".into()); }
            let duration = metadata.get("duration").and_then(Value::as_f64);
            validate_partial_range(request.start_seconds, request.end_seconds, duration, playlist)?;
        } else {
            if !supports_chapter_download(&metadata, ffmpeg_available) { return Err("Chapter downloads require valid chapter metadata and an available FFmpeg installation.".into()); }
            let available = chapters_from_metadata(&metadata);
            if available.is_empty() { return Err("This video does not expose chapter metadata. Use the custom start/end range instead.".into()); }
            for wanted in &request.selected_chapters {
                let chapter = available.iter().find(|c| c.index == wanted.index).ok_or_else(|| format!("Chapter {} is not present in the source video.", wanted.index))?;
                selected_chapters.push(chapter.clone());
            }
            selected_chapters.sort_by_key(|chapter| chapter.index);
            if selected_chapters.is_empty() { return Err("Select at least one chapter to download.".into()); }
        }
    }
    state.cancelled.store(false, Ordering::SeqCst);
    state.paused.store(false, Ordering::SeqCst);
    let exe = tool_path(&app, "yt-dlp.exe")?;
    let ffmpeg = tool_path(&app, "ffmpeg.exe")?;
    let ffprobe = tool_path(&app, "ffprobe.exe")?;
    let deno = tool_path(&app, "deno.exe")?;
    let folder = PathBuf::from(&request.folder);
    std::fs::create_dir_all(&folder).map_err(|e| format!("Cannot create download folder: {e}"))?;
    let chapters_mode = !selected_chapters.is_empty();
    let base_template = if chapters_mode {
        "%(autonumber)02d - %(title).100B [%(id)s] - section.%(ext)s"
    } else if playlist && request.playlist_folder {
        if request.numbering { "%(playlist_title)s/%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s" }
        else { "%(playlist_title)s/%(title).150B [%(id)s].%(ext)s" }
    } else if playlist && request.numbering {
        "%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s"
    } else { "%(title).150B [%(id)s].%(ext)s" };
    let output_template = if has_partial_range && !playlist && !chapters_mode {
        let start_label = format_time_label(request.start_seconds.unwrap_or(0.0));
        let end_label = format_time_label(request.end_seconds.unwrap_or(0.0));
        format!("%(title).130B - [{} - {}] [%(id)s].%(ext)s", start_label, end_label)
    } else { base_template.to_string() };
    let queue_id: String = request.queue_id.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-').take(80).collect();
    let temp_folder = folder.join(if queue_id.is_empty() { format!(".clipnest-temp-{}", std::process::id()) } else { format!(".clipnest-temp-{queue_id}") });
    let staged_output = temp_folder.join("output");
    let staged_temp = temp_folder.join("temp");
    tokio::fs::create_dir_all(&staged_output).await.map_err(|e| format!("Cannot create isolated output folder: {e}"))?;
    tokio::fs::create_dir_all(&staged_temp).await.map_err(|e| format!("Cannot create isolated temporary folder: {e}"))?;
    let mut cmd = Command::new(&exe);
    hide_console(&mut cmd);
    cmd.args(["--newline", "--no-color", "--encoding", "UTF-8", "--continue", "--retries", "3", "--fragment-retries", "3", "--concurrent-fragments", "4", "--http-chunk-size", "10M", "--merge-output-format", "mp4", "--ffmpeg-location"])
        .arg(ffmpeg.parent().unwrap_or(&ffmpeg)).arg("--output").arg(output_template)
        .arg("--paths").arg(format!("home:{}", staged_output.display()))
        .arg("--paths").arg(format!("temp:{}", staged_temp.display()));
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display())).arg("--remote-components").arg("ejs:github");
    if playlist {
        cmd.arg("--yes-playlist");
        let mut selected_indices = request.selected_playlist_items.clone();
        selected_indices.sort_unstable();
        selected_indices.dedup();
        cmd.arg("--playlist-items").arg(selected_indices.iter().map(usize::to_string).collect::<Vec<_>>().join(","));
    } else { cmd.arg("--no-playlist"); }
    if chapters_mode {
        let _ = app.emit("download-progress", json!({"percent":0.0,"progressKnown":false,"speed":"","eta":"","downloadedBytes":0,"completedChapters":0,"totalChapters":selected_chapters.len(),"stage":format!("Downloading Chapter 1 of {}; 0 completed",selected_chapters.len())}));
        // One yt-dlp session downloads all requested ranges and uses autonumber
        // to create separate temporary files. This avoids re-extracting the
        // same YouTube metadata once for every chapter.
        for ch in &selected_chapters { cmd.arg("--download-sections").arg(format!("*{:.3}-{:.3}", ch.start_seconds, ch.end_seconds)); }
    } else if let (Some(start), Some(end)) = (request.start_seconds, request.end_seconds) {
        cmd.arg("--download-sections").arg(format!("*{start:.3}-{end:.3}"));
    }
    if request.quality == "MP3" { cmd.args(["-f", "bestaudio/best", "--extract-audio", "--audio-format", "mp3", "--audio-quality", "192"]); }
    else {
        let selector = if let Some(format_id) = (!playlist).then(|| request.audio_format_id.as_deref()).flatten() {
            if format_id.is_empty() || !format_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { return Err("The selected audio track identifier is invalid.".into()); }
            let cap = quality_height_cap(&request.quality).map(|height| format!("[height<={height}]" )).unwrap_or_default();
            // Keep the selected audio format explicit in every fallback branch.
            // A generic "best" fallback can silently select a different audio track.
            format!("bestvideo[ext=mp4][vcodec^=avc1]{cap}+{format_id}/bestvideo{cap}+{format_id}")
        } else if has_partial_range || chapters_mode { section_format_selector(&request.quality) } else { video_format_selector(&request.quality) };
        cmd.arg("-f").arg(selector);
    }
    cmd.arg("--progress-template").arg("download:__CLIPNEST_PROGRESS__%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s");
    cmd.arg(&request.url);
    let initial_stage = if chapters_mode { format!("Downloading {} selected chapter(s); section progress may be limited by YouTube", selected_chapters.len()) }
        else if has_partial_range { "Downloading selected time range; section progress may be limited by YouTube".to_string() }
        else if playlist { format!("Downloading 1 of {} selected playlist items", request.selected_playlist_items.len()) }
        else { "Downloading media".to_string() };
    let _ = app.emit("download-progress", json!({"percent":0.0,"speed":"","eta":"","downloadedBytes":0,"stage":initial_stage,"currentItem":if playlist {1} else {0},"totalItems":if playlist {request.selected_playlist_items.len()} else {0}}));
    let run_result = run_ytdlp_command(&app, &state, cmd, selected_chapters.len(), staged_output.clone()).await;
    let (success, error_lines) = match run_result {
        Ok(result) => result,
        Err(error) => { if !state.paused.load(Ordering::SeqCst) { let _ = tokio::fs::remove_dir_all(&temp_folder).await; } return Err(error); }
    };
    if state.paused.load(Ordering::SeqCst) { return Err("Download paused; partial files retained for resume.".into()); }
    if state.cancelled.load(Ordering::SeqCst) { let _ = tokio::fs::remove_dir_all(&temp_folder).await; return Err("Download cancelled.".into()); }
    let process_error = if success { None } else {
        let detail = error_lines.iter().rev().take(5).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        Some(if detail.contains("HTTP Error 403: Forbidden") {
            format!("YouTube rejected the media stream (HTTP 403). yt-dlp could read the video details, but the media URL was denied or expired. Update/repair yt-dlp in ClipNest and retry.\n{}", detail)
        } else if detail.is_empty() {
            "yt-dlp failed. Check your connection, video availability, or yt-dlp version.".to_string()
        } else { format!("yt-dlp failed:\n{}", detail) })
    };
    // yt-dlp finalizes each playlist item/chapter into staged_output as soon
    // as that item is complete. Salvage and finalize every valid output even
    // when a later item makes the overall yt-dlp process exit unsuccessfully.
    let mut files = match collect_media_files(&staged_output) {
        Ok(files) => files,
        Err(error) => { let _ = tokio::fs::remove_dir_all(&temp_folder).await; return Err(error); }
    };
    if files.is_empty() {
        let _ = tokio::fs::remove_dir_all(&temp_folder).await;
        return Err(process_error.unwrap_or_else(|| "yt-dlp exited successfully but produced no completed media file in its isolated output directory.".into()));
    }
    if chapters_mode {
        files.sort_by_key(chapter_output_number);
        let mut renamed = Vec::with_capacity(files.len());
        for (position, file) in files.iter().enumerate() {
            if let Some(chapter) = selected_chapters.get(position) {
                let target = staged_output.join(chapter_output_filename(chapter, file, request.quality == "MP3", request.numbering));
                let target = unique_output_path(target);
                if let Err(error) = std::fs::rename(file, &target) {
                    let _ = tokio::fs::remove_dir_all(&temp_folder).await;
                    return Err(format!("Could not rename completed chapter {} output: {error}", chapter.index));
                }
                renamed.push(target);
            } else { renamed.push(file.clone()); }
        }
        files = renamed;
    }
    let expected_range = request.start_seconds.zip(request.end_seconds).map(|(start, end)| end - start);
    let mut finalized_files = Vec::with_capacity(files.len());
    let mut item_errors = Vec::new();
    for (i, file) in files.drain(..).enumerate() {
        let expected_duration = if chapters_mode { selected_chapters.get(i).map(|ch| ch.end_seconds - ch.start_seconds) } else { expected_range };
        if let Err(error) = validate_downloaded_media(&file, &ffprobe, request.quality == "MP3", expected_duration).await {
            item_errors.push(format!("{}: {error}", file.file_name().and_then(|name| name.to_str()).unwrap_or("completed item")));
            let _ = tokio::fs::remove_file(&file).await;
            continue;
        }
        let relative = match file.strip_prefix(&staged_output) {
            Ok(relative) => relative.to_path_buf(),
            Err(error) => { item_errors.push(format!("Cannot resolve staged output path: {error}")); continue; }
        };
        let relative = if chapters_mode { relative } else { strip_youtube_id_suffix(&relative) };
        let output_root = chapter_folder_name.as_ref().map(|name| folder.join(name)).unwrap_or_else(|| folder.clone());
        let destination = output_root.join(relative);
        if let Some(parent) = destination.parent() {
            if let Err(error) = tokio::fs::create_dir_all(parent).await {
                item_errors.push(format!("Cannot create final output folder: {error}"));
                continue;
            }
        }
        let destination = unique_output_path(destination);
        match tokio::fs::rename(&file, &destination).await {
            Ok(()) => finalized_files.push(destination),
            Err(error) => item_errors.push(format!("Could not move completed media into the selected download folder: {error}")),
        }
    }
    let _ = tokio::fs::remove_dir_all(&temp_folder).await;
    let file_paths: Vec<String> = finalized_files.iter().map(|file| file.to_string_lossy().to_string()).collect();
    if let Some(error) = process_error {
        return Err(format!("{error}\n{} completed item(s) were preserved in the selected folder.{}", finalized_files.len(),
            if item_errors.is_empty() { String::new() } else { format!("\nAdditional item errors: {}", item_errors.join("; ")) }));
    }
    if !item_errors.is_empty() {
        return Err(format!("{} completed item(s) were preserved, but {} item(s) could not be validated or finalized: {}",
            finalized_files.len(), item_errors.len(), item_errors.join("; ")));
    }
    if chapters_mode && finalized_files.len() != selected_chapters.len() {
        return Err(format!("Requested {} chapters, but only {} completed chapters were preserved.", selected_chapters.len(), finalized_files.len()));
    }
    let _ = app.emit("download-progress", json!({"percent":100.0,"progressKnown":true,"speed":"","eta":"","downloadedBytes":0,"completedChapters":selected_chapters.len(),"totalChapters":selected_chapters.len(),"stage":"Download complete"}));
    if let Err(error) = record_download(&app, &request, &file_paths) { let _ = app.emit("download-log", format!("Download completed, but duplicate history could not be saved: {error}")); }
    let _ = app.emit("download-complete", json!({"folder": folder.to_string_lossy(), "files": file_paths}));
    Ok(file_paths)
}
fn chapter_output_number(path: &PathBuf) -> usize {
    path.file_name().and_then(|name| name.to_str())
        .and_then(|name| name.split(" - ").next())
        .and_then(|number| number.parse::<usize>().ok())
        .unwrap_or(usize::MAX)
}
fn chapter_output_filename(chapter: &Chapter, source: &PathBuf, is_mp3: bool, numbering: bool) -> String {
    let title = safe_filename_component(&chapter.title, 100);
    let extension = source.extension().and_then(|value| value.to_str())
        .unwrap_or(if is_mp3 { "mp3" } else { "mp4" });
    if numbering { format!("{:02} - {}.{}", chapter.index, title, extension) }
    else { format!("{}.{}", title, extension) }
}
fn collect_media_files(root: &PathBuf) -> Result<Vec<PathBuf>, String> {
    fn visit(directory: &PathBuf, found: &mut Vec<PathBuf>) -> Result<(), String> {
        let entries = std::fs::read_dir(directory).map_err(|e| format!("Could not inspect isolated download output: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Could not read isolated output entry: {e}"))?;
            let path = entry.path();
            if path.is_dir() { visit(&path, found)?; }
            else if path.is_file() {
                let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                if matches!(extension.as_str(), "mp4" | "m4a" | "webm" | "mkv" | "mov" | "avi" | "mp3" | "opus" | "ogg" | "wav" | "flac" | "aac" | "mpeg" | "mpg" | "ts" | "3gp") { found.push(path); }
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, &mut files)?;
    files.sort();
    Ok(files)
}
fn strip_youtube_id_suffix(path: &PathBuf) -> PathBuf {
    let stem = path.file_stem().and_then(|name| name.to_str()).unwrap_or("download");
    let extension = path.extension().and_then(|name| name.to_str()).unwrap_or("");
    if stem.ends_with(']') {
        if let Some(open) = stem.rfind(" [") {
            let candidate = &stem[open + 2..stem.len() - 1];
            if candidate.len() == 11 && candidate.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                let clean = &stem[..open];
                return path.parent().unwrap_or_else(|| std::path::Path::new("")).join(format!("{clean}.{extension}"));
            }
        }
    }
    path.clone()
}
fn unique_output_path(path: PathBuf) -> PathBuf {
    if !path.exists() { return path; }
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new(""));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("download");
    let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for suffix in 2..10000 {
        let candidate = if extension.is_empty() { parent.join(format!("{stem} ({suffix})")) }
            else { parent.join(format!("{stem} ({suffix}).{extension}")) };
        if !candidate.exists() { return candidate; }
    }
    path
}
fn duration_is_close(actual: f64, expected: f64) -> bool {
    actual.is_finite() && actual > 0.0 && expected.is_finite() && expected > 0.0 && (actual - expected).abs() <= 4.0
}
async fn validate_downloaded_media(path: &PathBuf, ffprobe: &PathBuf, require_audio: bool, expected_duration: Option<f64>) -> Result<(), String> {
    let metadata = tokio::fs::metadata(path).await
        .map_err(|e| format!("yt-dlp reported a completed file, but it cannot be inspected: {e}"))?;
    if metadata.len() < 1024 {
        return Err("The downloaded file is empty or too small to be valid media.".into());
    }
    let mut cmd = Command::new(ffprobe);
    hide_console(&mut cmd);
    let output = cmd.args(["-v", "error", "-show_entries", "stream=codec_type:format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path).output().await.map_err(|e| format!("Could not validate the downloaded media with FFprobe: {e}"))?;
    if !output.status.success() {
        return Err("FFprobe could not read the downloaded file. It may be incomplete or corrupted.".into());
    }
    let streams = String::from_utf8_lossy(&output.stdout);
    let has_video = streams.lines().any(|line| line.trim() == "video");
    let has_audio = streams.lines().any(|line| line.trim() == "audio");
    if let Some(expected) = expected_duration {
        let actual = streams.lines().filter_map(|line| line.trim().parse::<f64>().ok()).find(|d| d.is_finite());
        let Some(actual) = actual else { return Err("FFprobe could not read the output duration for the requested section.".into()); };
        if !duration_is_close(actual, expected) { return Err(format!("The output duration ({actual:.2}s) does not match the requested section ({expected:.2}s); the section may be incomplete or inaccurately cut.")); }
    }
    let valid_streams = if require_audio { has_audio } else { has_video && has_audio };
    if !valid_streams {
        return Err(if require_audio {
            "The downloaded audio file has no valid audio stream; it is incomplete or corrupted.".into()
        } else if !has_video {
            "The downloaded file has no valid video stream; it is incomplete or corrupted.".into()
        } else {
            "The downloaded video has no audio stream; refusing to report it as a complete audiovisual download.".into()
        });
    }
    Ok(())
}
fn parse_progress_percent(line: &str) -> Option<f64> {
    let before_percent = line.split_once('%')?.0;
    let value = before_percent.split_whitespace().last()?.trim().parse::<f64>().ok()?;
    (value.is_finite() && (0.0..=100.0).contains(&value)).then_some(value)
}
fn parse_progress_field(line: &str, start: &str, end: &str) -> Option<String> {
    let after = line.split_once(start)?.1;
    let value = if end.is_empty() { after } else { after.split_once(end)?.0 };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}
fn parse_playlist_item_progress(line: &str) -> Option<(usize, usize)> {
    for marker in ["Downloading item ", "Downloading video ", "Downloading playlist item "] {
        if let Some(rest) = line.split_once(marker).map(|(_, rest)| rest) {
            let (current, total) = rest.split_once(" of ")?;
            let current = current.trim().parse::<usize>().ok()?;
            let total = total.split_whitespace().next()?.trim_matches(|ch: char| !ch.is_ascii_digit()).parse::<usize>().ok()?;
            if current > 0 && total > 0 && current <= total { return Some((current, total)); }
        }
    }
    None
}
fn emit_output(app: &AppHandle, line: &str) {
    if let Some((current, total)) = parse_playlist_item_progress(line) {
        let _ = app.emit("download-progress", json!({"percent":0.0,"progressKnown":false,"currentItem":current,"totalItems":total,"stage":format!("Downloading {current} of {total}")}));
    }
    // Fallback parser for yt-dlp versions/downloaders that print their normal
    // progress line instead of the custom template marker.
    if line.starts_with("[download]") && line.contains('%') && !line.contains("__CLIPNEST_PROGRESS__") {
        if let Some(percent) = parse_progress_percent(line) {
            let _ = app.emit("download-progress", json!({"percent":percent,"progressKnown":true,"speed":parse_progress_field(line," at "," ETA ").unwrap_or_default(),"eta":parse_progress_field(line," ETA ","").unwrap_or_default(),"downloadedBytes":0,"stage":"Downloading media","currentItem":0,"totalItems":0}));
            return;
        }
    }
    if line.contains("[Merger]") || line.contains("[ffmpeg]") || line.contains("[ExtractAudio]") || line.contains("[VideoRemuxer]") {
        let stage = if line.contains("[ExtractAudio]") { "Preparing your audio file" }
            else if line.contains("[VideoRemuxer]") { "Finishing video file" }
            else { "Combining audio and video" };
        let _ = app.emit("download-progress", json!({"percent":94.0,"progressKnown":true,"speed":"","eta":"","downloadedBytes":0,"stage":stage}));
    }
    if let Some(index) = line.find("__CLIPNEST_PROGRESS__") {
        let data = &line[index + "__CLIPNEST_PROGRESS__".len()..];
        let p: Vec<&str> = data.split('|').collect();
        let percent = p.first().unwrap_or(&"0%").trim().trim_end_matches('%').parse::<f64>().unwrap_or(0.0);
        let downloaded = p.get(3).unwrap_or(&"0").trim().parse::<u64>().unwrap_or(0);
        let total = p.get(4).unwrap_or(&"0").trim().parse::<u64>().unwrap_or(0);
        let estimated = p.get(5).unwrap_or(&"0").trim().parse::<u64>().unwrap_or(0);
        let known = percent > 0.0 || total > 0 || estimated > 0;
        let actual_percent = if total > 0 { downloaded as f64 * 100.0 / total as f64 } else if estimated > 0 { downloaded as f64 * 100.0 / estimated as f64 } else { percent };
        let _ = app.emit("download-progress", json!({
            "percent": actual_percent.clamp(0.0, 94.0), "progressKnown": known, "stage": if actual_percent >= 100.0 { "Preparing your file" } else { "Downloading media" },
            "speed": p.get(1).unwrap_or(&"").trim(), "eta": p.get(2).unwrap_or(&"").trim(),
            "downloadedBytes": downloaded, "stage": "Downloading media"
        }));
    } else if !line.trim().is_empty() { let _ = app.emit("download-log", line.to_string()); }
}
#[tauri::command]
async fn cancel_download(state: State<'_, DownloadState>) -> Result<(), String> {
    state.paused.store(false, Ordering::SeqCst);
    state.cancelled.store(true, Ordering::SeqCst);
    let pid = *state.pid.lock().map_err(|_| "Process state is unavailable.")?;
    if let Some(pid) = pid {
        let mut cmd = Command::new("taskkill.exe");
        hide_console(&mut cmd);
        let status = cmd.args(["/PID", &pid.to_string(), "/T", "/F"]).status().await
            .map_err(|e| format!("Could not stop download: {e}"))?;
        if !status.success() { return Err("Windows could not stop the download process.".into()); }
    }
    Ok(())
}
#[tauri::command]
async fn pause_download(state: State<'_, DownloadState>) -> Result<(), String> {
    state.cancelled.store(false, Ordering::SeqCst);
    state.paused.store(true, Ordering::SeqCst);
    let pid = *state.pid.lock().map_err(|_| "Process state is unavailable.")?;
    let Some(pid) = pid else {
        state.paused.store(false, Ordering::SeqCst);
        return Err("The download is already finalizing and cannot be paused safely.".into());
    };
    let mut cmd = Command::new("taskkill.exe");
    hide_console(&mut cmd);
    let status = cmd.args(["/PID", &pid.to_string(), "/T", "/F"]).status().await
        .map_err(|e| { state.paused.store(false, Ordering::SeqCst); format!("Could not pause download: {e}") })?;
    if !status.success() {
        state.paused.store(false, Ordering::SeqCst);
        return Err("Windows could not pause the download process.".into());
    }
    Ok(())
}
fn explorer_select_argument(path: &PathBuf) -> String {
    // Explorer's /select switch requires the target to be quoted after the comma
    // when paths contain spaces or non-ASCII characters.
    format!("/select,\"{}\"", path.display())
}
fn original_caption_language(info: &Value) -> Option<String> {
    let subtitle_maps = [info.get("subtitles"), info.get("automatic_captions")];
    if let Some(source) = info.get("language").and_then(Value::as_str) {
        let base = source.split(['-', '.']).next().unwrap_or(source);
        if let Some(language) = subtitle_maps.iter().flatten().find_map(|map| map.as_object().and_then(|tracks| {
            tracks.keys().find(|key| key.as_str() == source || key.as_str() == base || key.starts_with(&format!("{base}-")) || key.starts_with(&format!("{base}."))).cloned()
        })) { return Some(language); }
    }
    // YouTube often marks the source-language track with an `-orig` suffix even
    // when the extractor cannot determine the video's language metadata.
    subtitle_maps.iter().flatten().find_map(|map| map.as_object().and_then(|tracks| {
        tracks.keys().find(|key| key.ends_with("-orig") || key.ends_with(".orig")).cloned()
    }))
}
fn captions_to_text(source: &str, include_timestamps: bool) -> String {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut output = Vec::new();
    let mut seen_cues = HashSet::new();
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        if lines.is_empty() || lines[0].starts_with("WEBVTT") { continue; }
        let timestamp_index = lines.iter().position(|line| line.contains("-->"));
        let text_start = timestamp_index.map(|index| index + 1).unwrap_or_else(|| if lines[0].chars().all(|ch| ch.is_ascii_digit()) { 1 } else { 0 });
        let text = lines.iter().skip(text_start).map(|line| {
            line.replace("<i>", "").replace("</i>", "").replace("<b>", "").replace("</b>", "")
                .replace("<u>", "").replace("</u>", "").replace("&amp;", "&").replace("&lt;", "<")
                .replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
        }).collect::<Vec<_>>().join(" ");
        if text.trim().is_empty() { continue; }
        let normalized_text = text.trim().to_string();
        // Drop exact duplicate cue records (same text and exact time range), but
        // retain repeated dialogue/lyrics when the same text appears at a new time.
        let cue_key = timestamp_index.and_then(|index| lines.get(index))
            .map(|time| format!("{}|{}", time.replace(',', "."), normalized_text));
        if cue_key.as_ref().is_some_and(|key| !seen_cues.insert(key.clone())) { continue; }
        if include_timestamps {
            if let Some(time) = timestamp_index.and_then(|index| lines.get(index)) {
                output.push(format!("[{}] {}", time.replace(',', "."), normalized_text));
                continue;
            }
        }
        output.push(normalized_text);
    }
    if output.is_empty() { String::new() } else { output.join("\n") + "\n" }
}
#[tauri::command]
async fn download_captions(app: AppHandle, url: String, folder: String, timestamps: bool) -> Result<Vec<String>, String> {
    validate_url(&url)?;
    let metadata = json_from_yt(&app, &url, false).await?;
    let language = original_caption_language(&metadata).ok_or("This video does not provide captions or a transcript in an identifiable source language.")?;
    let exe = tool_path(&app, "yt-dlp.exe")?;
    let deno = tool_path(&app, "deno.exe")?;
    let output = PathBuf::from(folder);
    tokio::fs::create_dir_all(&output).await.map_err(|e| format!("Cannot create caption folder: {e}"))?;
    let staging = output.join(format!(".clipnest-captions-{}", std::process::id()));
    tokio::fs::create_dir_all(&staging).await.map_err(|e| format!("Cannot create caption staging folder: {e}"))?;
    let template = staging.join("%(title).150B.%(ext)s");
    let mut cmd = Command::new(exe);
    hide_console(&mut cmd);
    cmd.args(["--no-warnings", "--encoding", "UTF-8", "--skip-download", "--sub-format", "vtt/best", "--convert-subs", "srt", "--sub-langs"])
        .arg(&language)
        .arg(if metadata.get("subtitles").and_then(Value::as_object).map(|tracks| tracks.contains_key(&language)).unwrap_or(false) { "--write-subs" } else { "--write-auto-subs" })
        .arg("--output").arg(template)
        .arg("--js-runtimes").arg(format!("deno:{}", deno.display()))
        .arg("--remote-components").arg("ejs:github").arg("--no-playlist").arg(&url);
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    let result = timeout(Duration::from_secs(300), cmd.output()).await.map_err(|_| "Caption download timed out after 5 minutes.".to_string())?.map_err(|e| format!("Could not start caption downloader: {e}"))?;
    let command_error = String::from_utf8_lossy(&result.stderr).trim().to_string();
    // yt-dlp can report a late subtitle HTTP 429 even after writing the caption
    // successfully. Inspect staged outputs before treating a nonzero exit as failure.
    let mut staged_captions = Vec::new();
    for entry in std::fs::read_dir(&staging).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_file() && matches!(path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "srt" | "vtt" | "ass" | "lrc") { staged_captions.push(path); }
    }
    if staged_captions.is_empty() {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(if !result.status.success() && !command_error.is_empty() { command_error }
            else { format!("No original-language captions were available ({language}).") });
    }
    staged_captions.sort_by_key(|path| if path.extension().and_then(|e| e.to_str()).map(|ext| ext.eq_ignore_ascii_case("srt")).unwrap_or(false) { 0 } else { 1 });
    staged_captions.truncate(1); // Keep one selected original-language transcript instead of producing duplicate files.
    let mut captions = Vec::new();
    for staged in staged_captions {
        let content = tokio::fs::read_to_string(&staged).await.map_err(|e| format!("Could not read downloaded captions: {e}"))?;
        let transcript = captions_to_text(&content, timestamps);
        if transcript.trim().is_empty() { continue; }
        let stem = staged.file_stem().and_then(|name| name.to_str()).unwrap_or("transcript");
        let destination = unique_output_path(output.join(format!("{stem}.txt")));
        tokio::fs::write(&destination, transcript).await.map_err(|e| format!("Could not save transcript text: {e}"))?;
        captions.push(destination.to_string_lossy().to_string());
    }
    if captions.is_empty() {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(if !result.status.success() && !command_error.is_empty() { command_error }
            else { format!("Caption download returned files, but no readable transcript text was found ({language}).") });
    }
    let _ = tokio::fs::remove_dir_all(&staging).await;
    Ok(captions)
}

fn extractive_summary(transcript: &str, max_sentences: usize) -> String {
    let stop_words: HashSet<&str> = [
        "the","a","an","and","or","but","if","then","so","to","of","in","on","at","for","from","by","with","as","is","are","was","were","be","been","being","it","this","that","these","those","i","you","he","she","we","they","them","his","her","our","your","their","not","do","does","did","have","has","had","can","could","will","would","should","just","about","into","than","very",
        "و","في","من","على","إلى","عن","أن","إن","هو","هي","هذا","هذه","ذلك","التي","الذي","ما","لا","لم","لن","كان","كانت","يكون","مع","كل","ثم","أو","لكن","كما","بعد","قبل","بين","عند","حتى","أنا","نحن","هم","هن","قد","لقد","أي","بعض"
    ].into_iter().collect();
    let units: Vec<String> = transcript.split(|ch: char| matches!(ch, '\n' | '.' | '!' | '?' | '؟' | '。' | '！' | '？'))
        .map(str::trim).filter(|s| s.chars().count() >= 18).map(str::to_string).collect();
    if units.is_empty() {
        return transcript.lines().filter(|line| !line.trim().is_empty()).take(max_sentences)
            .map(|line| format!("- {}", line.trim())).collect::<Vec<_>>().join("\n");
    }
    let tokens = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| word.chars().count() > 2 && !stop_words.contains(*word))
            .map(str::to_string).collect()
    };
    let mut frequencies: HashMap<String, usize> = HashMap::new();
    for unit in &units { for word in tokens(unit) { *frequencies.entry(word).or_insert(0) += 1; } }
    let mut ranked: Vec<(usize, f64)> = units.iter().enumerate().map(|(index, unit)| {
        let words = tokens(unit);
        let score = if words.is_empty() { 0.0 } else {
            words.iter().map(|word| *frequencies.get(word).unwrap_or(&0) as f64).sum::<f64>() / words.len() as f64
        };
        (index, score * (1.0 + (words.len().min(24) as f64 / 48.0)))
    }).collect();
    ranked.sort_by(|a,b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut selected: Vec<usize> = ranked.into_iter().filter(|(_,score)| *score > 0.0).take(max_sentences).map(|(index,_)|index).collect();
    if selected.is_empty() { selected=(0..units.len().min(max_sentences)).collect(); }
    selected.sort_unstable();
    selected.into_iter().map(|index| format!("- {}", units[index])).collect::<Vec<_>>().join("\n")
}
#[tauri::command]
async fn summarize_video(app: AppHandle, url: String, folder: String) -> Result<Vec<String>, String> {
    validate_url(&url)?;
    // Reuse the proven caption-download pipeline; no external AI API or model is used.
    let transcripts = download_captions(app, url, folder.clone(), false).await?;
    let transcript_path = transcripts.first().ok_or("Caption download returned no transcript path.")?;
    let transcript = tokio::fs::read_to_string(transcript_path).await
        .map_err(|e| format!("Could not read the downloaded transcript: {e}"))?;
    let summary = extractive_summary(&transcript, 8);
    if summary.trim().is_empty() { return Err("The transcript did not contain enough text to summarize.".into()); }
    let source = PathBuf::from(transcript_path);
    let stem = source.file_stem().and_then(|name| name.to_str()).unwrap_or("video");
    let destination = unique_output_path(PathBuf::from(folder).join(format!("{stem} - Summary.txt")));
    let content = format!("ClipNest — Quick Extractive Summary\n\n{summary}\n\nNote: This summary selects relevant transcript sentences. It is not an AI-generated paraphrase.\n");
    tokio::fs::write(&destination, content).await
        .map_err(|e| format!("Could not save the summary: {e}"))?;
    Ok(vec![destination.to_string_lossy().to_string()])
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    let p = PathBuf::from(path.replace('/', "\\"));
    // std Command, not the tokio Command imported at the top of the file.
    let mut explorer = std::process::Command::new("explorer.exe");

    if p.is_file() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // raw_arg: Explorer needs /select,"path" exactly, without Rust's escaping.
            explorer.raw_arg(explorer_select_argument(&p));
        }
        #[cfg(not(windows))]
        explorer.arg(explorer_select_argument(&p));
    } else if p.is_dir() {
        explorer.arg(&p);
    } else if let Some(parent) = p.parent().filter(|parent| parent.is_dir()) {
        explorer.arg(parent);
    } else {
        return Err(format!(
            "The download file or its destination folder no longer exists: {}",
            p.display()
        ));
    }

    explorer.spawn().map(|_| ()).map_err(|e| e.to_string())
}
pub fn run() {
    tauri::Builder::default().plugin(tauri_plugin_clipboard_manager::init()).manage(DownloadState::default()).manage(MetadataCache::default()).manage(DownloadHistory::default())
        .invoke_handler(tauri::generate_handler![preview, download, audio_language::inspect_audio_tracks, audio_language::download_with_audio_language, check_download_duplicate, external_platforms::preview_external, external_platforms::download_external, download_captions, summarize_video, cancel_download, pause_download, default_folder, choose_folder, reveal_path, tools_status, install_tools])
        .run(tauri::generate_context!()).expect("error while running ClipNest");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playlist_preview_excludes_placeholder_entries_without_renumbering_valid_items() {
        let entries = vec![
            json!({"id":"valid-one","title":"Valid video","duration":120.0,"url":"https://www.youtube.com/watch?v=valid-one","playlist_index":1}),
            json!({"id":"missing","duration":null,"playlist_index":2}),
            json!({"id":"valid-live","title":"Live stream","url":"https://www.youtube.com/watch?v=valid-live","playlist_index":3}),
            json!({"id":"placeholder","title":"Untitled video","duration":null,"playlist_index":4}),
        ];
        let selected: Vec<(usize, String)> = entries.iter().enumerate().filter_map(|(i, entry)| {
            let title = entry.get("title").and_then(Value::as_str).map(str::trim)
                .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("Untitled video"))?;
            let url = video_url(entry);
            if url.is_empty() { return None; }
            Some((playlist_index(entry, i + 1), title.to_string()))
        }).collect();
        assert_eq!(selected, vec![(1, "Valid video".to_string()), (3, "Live stream".to_string())]);
    }

    #[test]
    fn extractive_summary_returns_relevant_transcript_sentences_in_source_order() {
        let transcript = "Today we discuss gardening.\nGardening requires water and sunlight for healthy plants.\nThe football match starts at seven.\nWater and sunlight help plants grow.";
        let summary = extractive_summary(transcript, 2);
        assert!(summary.contains("Gardening requires water and sunlight"));
        assert!(summary.contains("Water and sunlight help plants grow"));
        assert!(!summary.contains("football match"));
    }
    #[test]
    fn extractive_summary_handles_short_or_empty_transcripts() {
        assert!(extractive_summary("", 5).is_empty());
        assert_eq!(extractive_summary("A short caption cue.", 5), "- A short caption cue");
    }
    #[test]
    fn explorer_select_argument_quotes_unicode_paths_with_spaces() {
        let path = PathBuf::from(r"C:\Users\Ragheb\Downloads\فيديو جديد.mp4");
        assert_eq!(explorer_select_argument(&path), r#"/select,"C:\Users\Ragheb\Downloads\فيديو جديد.mp4""#);
    }
    #[test]
    fn transcript_text_removes_timestamps_by_default_and_can_keep_them() {
        let source = "1\n00:00:01,200 --> 00:00:03,400\nHello <i>world</i> &amp; everyone\n\n2\n00:00:04,000 --> 00:00:05,000\nSecond line\n";
        assert_eq!(captions_to_text(source, false), "Hello world & everyone\nSecond line\n");
        assert_eq!(captions_to_text(source, true), "[00:00:01.200 --> 00:00:03.400] Hello world & everyone\n[00:00:04.000 --> 00:00:05.000] Second line\n");
    }
    #[test]
    fn transcript_preserves_repeated_words_at_distinct_times() {
        let source = "1\n00:00:01,000 --> 00:00:02,000\nRepeated line\n\n2\n00:00:02,000 --> 00:00:03,000\nRepeated line\n\n3\n00:00:03,000 --> 00:00:04,000\nDifferent line\n\n4\n00:00:04,000 --> 00:00:05,000\nRepeated line\n";
        assert_eq!(captions_to_text(source, false), "Repeated line\nRepeated line\nDifferent line\nRepeated line\n");
        assert_eq!(captions_to_text(source, true), "[00:00:01.000 --> 00:00:02.000] Repeated line\n[00:00:02.000 --> 00:00:03.000] Repeated line\n[00:00:03.000 --> 00:00:04.000] Different line\n[00:00:04.000 --> 00:00:05.000] Repeated line\n");
    }
    #[test]
    fn transcript_deduplicates_exact_duplicate_caption_cues() {
        let source = "1\n00:00:01,000 --> 00:00:02,000\nSame cue\n\n1\n00:00:01,000 --> 00:00:02,000\nSame cue\n\n2\n00:00:02,000 --> 00:00:03,000\nSame cue\n";
        assert_eq!(captions_to_text(source, false), "Same cue\nSame cue\n");
    }
    #[tokio::test]
    async fn atomic_replace_restores_previous_file_when_activation_fails() {
        let root = std::env::temp_dir().join(format!("clipnest-atomic-rollback-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root).await.unwrap();
        let destination = root.join("tool.exe");
        let backup = root.join("tool.exe.backup");
        let missing_stage = root.join("missing.stage");
        tokio::fs::write(&backup, b"previous").await.unwrap();
        assert!(atomic_replace_file(&missing_stage, &destination).await.is_err());
        assert_eq!(tokio::fs::read(&destination).await.unwrap().as_slice(), b"previous");
        assert!(!tokio::fs::try_exists(&backup).await.unwrap());
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
    #[tokio::test]
    async fn atomic_replace_activates_verified_file_and_removes_backup() {
        let root = std::env::temp_dir().join(format!("clipnest-atomic-commit-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root).await.unwrap();
        let destination = root.join("tool.exe");
        let staged = root.join("tool.exe.staged");
        tokio::fs::write(&destination, b"previous").await.unwrap();
        tokio::fs::write(&staged, b"verified").await.unwrap();
        atomic_replace_file(&staged, &destination).await.unwrap();
        assert_eq!(tokio::fs::read(&destination).await.unwrap().as_slice(), b"verified");
        assert!(!tokio::fs::try_exists(&root.join("tool.exe.backup")).await.unwrap());
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
    #[test]
    fn original_caption_language_prefers_metadata_language_and_matches_region_tags() {
        let info = json!({"language":"en-US","subtitles":{"fr":[{}],"en-orig":[{}]},"automatic_captions":{"es":[{}]}});
        assert_eq!(original_caption_language(&info).as_deref(), Some("en-orig"));
    }
    #[test]
    fn original_caption_language_detects_original_track_when_source_metadata_is_missing() {
        let info = json!({"automatic_captions":{"de":[{}],"en-orig":[{}]}});
        assert_eq!(original_caption_language(&info).as_deref(), Some("en-orig"));
    }
    #[test]
    fn original_caption_language_returns_none_when_no_tracks_exist() {
        assert_eq!(original_caption_language(&json!({"language":"en"})), None);
    }
    #[test]
    fn partial_filename_time_labels_are_human_readable() {
        assert_eq!(format_time_label(3583.0), "00.59.43");
        assert_eq!(format_time_label(7122.0), "01.58.42");
        assert_eq!(format_time_label(3661.9), "01.01.01");
    }
    #[test]
    fn section_duration_validation_rejects_full_source_and_empty_outputs() {
        assert!(duration_is_close(301.5, 300.0));
        assert!(!duration_is_close(3600.0, 300.0));
        assert!(!duration_is_close(0.0, 300.0));
    }
    #[test]
    fn chapter_file_sorting_uses_numeric_prefix_for_three_digit_indices() {
        let two = PathBuf::from("02 - Chapter.mp4");
        let ninety_nine = PathBuf::from("99 - Chapter.mp4");
        let one_hundred = PathBuf::from("100 - Chapter.mp4");
        assert!(chapter_output_number(&two) < chapter_output_number(&ninety_nine));
        assert!(chapter_output_number(&ninety_nine) < chapter_output_number(&one_hundred));
    }
    #[test]
    fn media_output_collection_finds_unicode_named_files_recursively_and_ignores_temp_data() {
        let root = std::env::temp_dir().join(format!("clipnest-output-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("playlist")).unwrap();
        std::fs::write(root.join("playlist").join("01 - مقدمة.mp4"), b"media").unwrap();
        std::fs::write(root.join("fragment.part"), b"temporary").unwrap();
        std::fs::write(root.join("thumbnail.jpg"), b"image").unwrap();
        let files = collect_media_files(&root).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].file_name().unwrap().to_string_lossy().contains("مقدمة"));
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn partial_range_validation_rejects_invalid_or_out_of_bounds_ranges() {
        assert!(validate_partial_range(Some(0.0), Some(300.0), Some(600.0), false).is_ok());
        assert!(validate_partial_range(Some(300.0), Some(300.0), Some(600.0), false).is_err());
        assert!(validate_partial_range(Some(0.0), Some(601.0), Some(600.0), false).is_err());
        assert!(validate_partial_range(Some(0.0), Some(10.0), Some(600.0), true).is_err());
    }
    #[test]
    fn chapter_metadata_uses_next_start_and_duration_for_missing_end_times() {
        let info = json!({"duration": 40, "chapters": [
            {"start_time":0.0,"end_time":10.0,"title":"Intro"},
            {"start_time":10.0,"title":"Chapter 2"}
        ]});
        let chapters = chapters_from_metadata(&info);
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].end_seconds, 10.0);
        assert_eq!(chapters[1].end_seconds, 40.0);
        assert_eq!(chapters[1].index, 2);
    }
    #[test]
    fn youtube_id_is_resolved_for_watch_short_and_shorts_urls() {
        assert_eq!(youtube_id_from_url("https://youtube.com/watch?v=abc123&list=xyz"), "abc123");
        assert_eq!(youtube_id_from_url("https://youtu.be/abc123?t=30"), "abc123");
        assert_eq!(youtube_id_from_url("https://youtube.com/shorts/abc123"), "abc123");
    }
    #[test]
    fn chapter_filename_sanitizing_preserves_arabic_and_removes_windows_invalid_chars() {
        assert_eq!(safe_filename_component("مقدمة: قصة/عمل", 100), "مقدمة- قصة-عمل");
        assert_eq!(safe_filename_component("...", 100), "Chapter");
    }
    #[test]
    fn only_supported_youtube_hosts_are_accepted() {
        assert!(validate_url("https://www.youtube.com/watch?v=abc").is_ok());
        assert!(validate_url("https://youtu.be/abc").is_ok());
        assert!(validate_url("https://youtube.com/playlist?list=abc").is_ok());
        assert!(validate_url("https://example.com/watch?v=abc").is_err());
        assert!(validate_url("file:///C:/private.txt").is_err());
    }
    #[test]
    fn deno_sha256_parser_accepts_coreutils_and_powershell_formats() {
        let coreutils = format!("{}  deno-x86_64-pc-windows-msvc.zip", "a".repeat(64));
        let powershell = format!("Algorithm : SHA256\nHash : {}\nPath : deno.zip", "B".repeat(64));
        assert_eq!(parse_sha256(&coreutils).unwrap(), "a".repeat(64));
        assert_eq!(parse_sha256(&powershell).unwrap(), "b".repeat(64));
        assert!(parse_sha256("Algorithm : SHA256\nPath : deno.zip").is_err());
    }
    #[test]
    fn partial_ranges_require_finite_ordered_times_within_duration() {
        assert!(validate_partial_range(Some(0.0), Some(10.0), Some(10.0), false).is_ok());
        assert!(validate_partial_range(Some(10.0), Some(10.0), Some(20.0), false).is_err());
        assert!(validate_partial_range(Some(-1.0), Some(5.0), Some(20.0), false).is_err());
        assert!(validate_partial_range(Some(f64::NAN), Some(5.0), Some(20.0), false).is_err());
        assert!(validate_partial_range(Some(0.0), Some(21.0), Some(20.0), false).is_err());
        assert!(validate_partial_range(Some(0.0), None, Some(20.0), false).is_err());
        assert!(validate_partial_range(Some(0.0), Some(5.0), Some(20.0), true).is_err());
        assert!(validate_partial_range(None, None, None, false).is_ok());
    }
    #[test]
    fn partial_download_capability_requires_direct_media_and_ffmpeg() {
        let video = json!({"duration": 30, "formats": [{
            "protocol":"https", "url":"https://media.example/video", "vcodec":"avc1", "acodec":"none"
        }]});
        assert!(supports_partial_download(&video, true));
        assert!(!supports_partial_download(&video, false));
        let hls = json!({"duration":30,"formats":[{"protocol":"m3u8_native","url":"https://media.example/list.m3u8","vcodec":"avc1"}]});
        assert!(!supports_partial_download(&hls, true));
    }
    #[test]
    fn official_checksum_manifest_parser_finds_exact_tool() {
        let sums = "abcdef0123456789  yt-dlp.exe\n1111111111111111  another.exe";
        assert_eq!(expected_hash(sums, "yt-dlp.exe").unwrap(), "abcdef0123456789");
        assert!(expected_hash(sums, "ffmpeg.exe").is_err());
    }
    #[test]
    fn format_selectors_prioritize_tv_friendly_h264_aac_and_respect_dynamic_quality_caps() {
        let selector = video_format_selector("720p");
        assert!(selector.starts_with("bestvideo[ext=mp4][vcodec^=avc1][height<=720]+bestaudio[ext=m4a][acodec^=mp4a]"));
        assert!(selector.contains("best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=720]"));
        assert!(selector.ends_with("/bestvideo[height<=720]+bestaudio/best[height<=720]/bestvideo+bestaudio/best"));
        assert!(video_format_selector("1440p").contains("[height<=1440]"));
        assert!(!video_format_selector("1080p").contains("bv*"));
        assert!(video_format_selector("Best").starts_with("bestvideo[ext=mp4][vcodec^=avc1]+bestaudio[ext=m4a][acodec^=mp4a]"));
    }
    #[test]
    fn playlist_indices_are_one_based_and_fallback_without_skipping_first_item() {
        assert_eq!(playlist_index(&json!({"playlist_index":1}), 1), 1);
        assert_eq!(playlist_index(&json!({"playlist_index":2}), 2), 2);
        assert_eq!(playlist_index(&json!({}), 1), 1);
    }
    #[test]
    fn flat_playlist_ids_resolve_to_watch_urls() {
        let item = json!({"id":"abcdefghijk","title":"Test"});
        assert_eq!(video_url(&item), "https://www.youtube.com/watch?v=abcdefghijk");
    }
    #[test]
    fn single_mode_estimates_use_only_the_first_video_duration() {
        let video = json!({"duration": 60, "formats":[{"height":720,"vcodec":"avc1","tbr":1000}]});
        let playlist_entries = vec![json!({"duration":60}),json!({"duration":120})];
        let single_sizes = estimate_sizes(&video, &[]);
        let playlist_sizes = estimate_sizes(&video, &playlist_entries);
        assert_eq!(single_sizes["720p"]["bytes"].as_u64(), Some(8_700_000));
        assert_eq!(playlist_sizes["720p"]["bytes"].as_u64(), Some(26_100_000));
        assert_eq!(single_sizes["MP3"]["bytes"].as_u64(), Some(1_440_000));
    }
    #[test]
    fn playlist_size_estimate_prefers_h264_mp4_bitrate_over_higher_vp9_bitrate() {
        let video = json!({"duration": 60, "formats": [
            {"height":720,"ext":"mp4","vcodec":"avc1.42001e","acodec":"none","tbr":1000.0},
            {"height":720,"ext":"webm","vcodec":"vp9","acodec":"none","tbr":2500.0},
            {"vcodec":"none","acodec":"mp4a.40.2","abr":128.0}
        ]});
        let entries = vec![json!({"duration":60}),json!({"duration":120})];
        let sizes = estimate_sizes(&video, &entries);
        assert_eq!(sizes["720p"]["bytes"].as_u64(), Some(25_380_000));
    }
    #[test]
    fn playlist_estimates_are_based_on_all_durations_and_marked_approximate() {
        let video = json!({"duration": 60, "formats":[{"height":720,"vcodec":"avc1","tbr":1000}]});
        let entries = vec![json!({"duration":60}),json!({"duration":120})];
        let sizes = estimate_sizes(&video,&entries);
        assert_eq!(sizes["720p"]["bytes"].as_u64(), Some(26_100_000));
        assert_eq!(sizes["720p"]["approximate"].as_bool(), Some(true));
        assert_eq!(sizes["MP3"]["bytes"].as_u64(), Some(4_320_000));
    }
    #[test]
    fn progress_parser_reads_yt_dlp_default_progress() {
        assert_eq!(parse_progress_percent("[download]  34.5% of 10.00MiB at 2.00MiB/s ETA 00:03"), Some(34.5));
        assert_eq!(parse_progress_percent("[download] 100% of 10.00MiB"), Some(100.0));
        assert_eq!(parse_progress_percent("[Merger] Merging formats into"), None);
    }
    #[test]
    fn progress_parser_rejects_invalid_percent() {
        assert_eq!(parse_progress_percent("[download] 120% of 1MiB"), None);
        assert_eq!(parse_progress_percent("[download] unknown% of 1MiB"), None);
    }
    #[test]
    fn section_download_prefers_progressive_tv_friendly_streams_and_dynamic_caps() {
        let selector = section_format_selector("720p");
        assert!(selector.starts_with("best[ext=mp4][vcodec^=avc1][acodec^=mp4a][height<=720]"));
        assert!(selector.contains("bestvideo[ext=mp4][vcodec^=avc1][height<=720]+bestaudio[ext=m4a][acodec^=mp4a]"));
        assert!(section_format_selector("1440p").contains("[height<=1440]"));
        assert!(!selector.starts_with("bestvideo+bestaudio"));
    }
    #[test]
    fn available_quality_options_only_include_real_video_resolutions() {
        let info = json!({"formats":[
            {"height":360,"vcodec":"avc1.42001e","acodec":"mp4a.40.2"},
            {"height":720,"vcodec":"vp9","acodec":"none"},
            {"height":720,"vcodec":"avc1","acodec":"none"},
            {"height":1080,"vcodec":"none","acodec":"mp4a"},
            {"height":0,"vcodec":"avc1","acodec":"none"}
        ]});
        assert_eq!(available_quality_options(&info), vec!["Best", "360p", "720p", "MP3"]);
    }
    #[test]
    fn playlist_item_progress_parses_current_and_total_without_confusing_video_progress() {
        assert_eq!(parse_playlist_item_progress("[download] Downloading item 3 of 15"), Some((3,15)));
        assert_eq!(parse_playlist_item_progress("Downloading video 1 of 2"), Some((1,2)));
        assert_eq!(parse_playlist_item_progress("[download] 45.2% of 100MiB"), None);
    }
    #[test]
    fn explorer_select_argument_keeps_unicode_and_spaces_in_one_switch() {
        let path = PathBuf::from(r"C:\Users\Test User\Downloads\فيديو test.mp4");
        assert_eq!(explorer_select_argument(&path), r#"/select,"C:\Users\Test User\Downloads\فيديو test.mp4""#);
    }
    #[test]
    fn final_output_names_strip_only_the_youtube_id_suffix() {
        let with_id = PathBuf::from("playlist/01 - A readable title [abcdefghijk].mp4");
        assert_eq!(strip_youtube_id_suffix(&with_id), PathBuf::from("playlist/01 - A readable title.mp4"));
        let bracket_title = PathBuf::from("A title [special edition].mp4");
        assert_eq!(strip_youtube_id_suffix(&bracket_title), bracket_title);
    }
    #[test]
    fn chapter_video_folder_names_are_safe_and_have_a_fallback() {
        assert_eq!(safe_filename_component("A/B: C?", 120), "A-B- C-");
        assert_eq!(safe_filename_component("...", 120), "Chapter");
    }
    #[test]
    fn chapter_output_filename_can_omit_numbering() {
        let chapter = Chapter { index: 3, title: "A/B: C?".into(), start_seconds: 0.0, end_seconds: 10.0 };
        assert_eq!(chapter_output_filename(&chapter, &PathBuf::from("section.mp4"), false, false), "A-B- C-.mp4");
    }
    #[test]
    fn chapter_output_files_start_with_a_two_digit_one_based_number() {
        let chapter = Chapter { index: 3, title: "A/B: C?".into(), start_seconds: 0.0, end_seconds: 10.0 };
        assert_eq!(chapter_output_filename(&chapter, &PathBuf::from("section.mp4"), false, true), "03 - A-B- C-.mp4");
        let first = Chapter { index: 1, title: "Introduction".into(), start_seconds: 0.0, end_seconds: 10.0 };
        assert_eq!(chapter_output_filename(&first, &PathBuf::from("section.m4a"), true, true), "01 - Introduction.m4a");
    }

}
