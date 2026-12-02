use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, sync::{atomic::{AtomicBool, Ordering}, Mutex}, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{io::{AsyncBufReadExt, BufReader}, process::Command, time::timeout};

#[derive(Default)]
pub struct DownloadState { pid: Mutex<Option<u32>>, cancelled: AtomicBool }

#[derive(Serialize)]
pub struct PlaylistItem { id: String, title: String, duration: Option<f64>, url: String }
#[derive(Serialize)]
pub struct PreviewResult {
    title: String, channel: String, duration: Option<f64>, thumbnail: Option<String>,
    is_playlist: bool, playlist_title: Option<String>, playlist_count: usize,
    entries: Vec<PlaylistItem>, sizes: Value, video_url: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    url: String, mode: String, quality: String, folder: String,
    playlist_folder: bool, numbering: bool,
}

fn tool_path(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let base = app.path().resource_dir().map_err(|e| e.to_string())?;
    let cwd = std::env::current_dir().unwrap_or_default();
    for p in [base.join(name), base.join("resources").join(name), base.join("tools").join(name), cwd.join("tools").join(name), cwd.join("src-tauri").join("tools").join(name)] {
        if p.exists() { return Ok(p); }
    }
    Err(format!("Missing bundled tool: {name}"))
}
fn validate_url(url: &str) -> Result<(), String> {
    let u = url.trim().to_lowercase();
    if (u.starts_with("https://www.youtube.com/") || u.starts_with("https://youtube.com/")
        || u.starts_with("https://m.youtube.com/") || u.starts_with("https://youtu.be/")
        || u.starts_with("https://music.youtube.com/")) { Ok(()) }
    else { Err("Please enter a valid YouTube URL.".into()) }
}
async fn json_from_yt(app: &AppHandle, url: &str, playlist: bool) -> Result<Value, String> {
    let exe = tool_path(app, "yt-dlp.exe")?;
    let mut cmd = Command::new(exe);
    cmd.args(["--dump-single-json", "--skip-download", "--no-warnings", "--no-progress", "--ignore-errors"]);
    if playlist { cmd.arg("--flat-playlist"); } else { cmd.arg("--no-playlist"); }
    cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let output = timeout(Duration::from_secs(75), cmd.output()).await
        .map_err(|_| "Preview timed out. Try again or check the URL.".to_string())?
        .map_err(|e| format!("Could not start yt-dlp: {e}"))?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().rev().find(|l| l.trim_start().starts_with('{'))
        .ok_or_else(|| String::from_utf8_lossy(&output.stderr).trim().to_string())?;
    serde_json::from_str(line).map_err(|e| format!("Invalid metadata response: {e}"))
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
fn size_from_format(f: &Value, duration: f64) -> Option<f64> {
    f.get("filesize").or_else(|| f.get("filesize_approx")).and_then(Value::as_f64)
        .or_else(|| f.get("tbr").or_else(|| f.get("abr")).and_then(Value::as_f64).filter(|b| *b > 0.0)
            .map(|kbps| duration * kbps * 1000.0 / 8.0))
}
fn estimate_sizes(info: &Value, entries: &[Value]) -> Value {
    let formats = info.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();
    let duration = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let mut sizes = serde_json::Map::new();
    for (label, cap, fallback) in [("Best", 4320_i64, 5500.0), ("1080p",1080,5000.0),("720p",720,2800.0),("480p",480,1400.0),("360p",360,800.0)] {
        let mut candidates: Vec<&Value> = formats.iter().filter(|f| {
            let vc = f.get("vcodec").and_then(Value::as_str).unwrap_or("none");
            let h = f.get("height").and_then(Value::as_i64).unwrap_or(0);
            vc != "none" && h > 0 && h <= cap
        }).collect();
        candidates.sort_by_key(|f| f.get("height").and_then(Value::as_i64).unwrap_or(0));
        let selected = candidates.last().copied();
        let bitrate = selected.and_then(|f| f.get("tbr").and_then(Value::as_f64))
            .unwrap_or(fallback);
        let total_duration: f64 = if entries.is_empty() { duration } else {
            entries.iter().map(|e| e.get("duration").and_then(Value::as_f64).unwrap_or(0.0)).sum()
        };
        let bytes = if total_duration > 0.0 { total_duration * bitrate * 1000.0 / 8.0 } else {
            selected.and_then(|f| size_from_format(f, duration)).unwrap_or(0.0)
        };
        sizes.insert(label.to_string(), json!({"bytes": bytes as u64, "approximate": true}));
    }
    let total_duration: f64 = if entries.is_empty() { duration } else {
        entries.iter().map(|e| e.get("duration").and_then(Value::as_f64).unwrap_or(0.0)).sum()
    };
    sizes.insert("MP3".into(), json!({"bytes": (total_duration * 192000.0 / 8.0) as u64, "approximate": true}));
    Value::Object(sizes)
}
#[tauri::command]
pub async fn preview(app: AppHandle, url: String, mode: String) -> Result<PreviewResult, String> {
    validate_url(&url)?;
    let want_list = mode == "playlist";
    let meta = json_from_yt(&app, &url, want_list).await?;
    let raw_entries = meta.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let is_playlist = want_list && !raw_entries.is_empty();
    let first_url = if is_playlist { video_url(&raw_entries[0]) } else { url.clone() };
    if first_url.is_empty() { return Err("Playlist has no playable first video.".into()); }
    let video = if is_playlist { json_from_yt(&app, &first_url, false).await? } else { meta.clone() };
    let entries: Vec<PlaylistItem> = raw_entries.iter().enumerate().map(|(i,e)| {
        let id = e.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        PlaylistItem {
            id: if id.is_empty() { format!("entry-{i}") } else { id.clone() },
            title: e.get("title").and_then(Value::as_str).unwrap_or("Untitled video").to_string(),
            duration: e.get("duration").and_then(Value::as_f64),
            url: video_url(e),
        }
    }).collect();
    let sizes = estimate_sizes(&video, &raw_entries);
    Ok(PreviewResult {
        title: video.get("title").and_then(Value::as_str).unwrap_or("Video").to_string(),
        channel: video.get("channel").or_else(|| video.get("uploader")).and_then(Value::as_str).unwrap_or("").to_string(),
        duration: video.get("duration").and_then(Value::as_f64),
        thumbnail: video.get("thumbnail").and_then(Value::as_str).map(str::to_string),
        is_playlist, playlist_title: meta.get("title").and_then(Value::as_str).map(str::to_string),
        playlist_count: raw_entries.len(), entries, sizes, video_url: first_url,
    })
}
#[tauri::command]
pub fn default_folder() -> String {
    std::env::var("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads").to_string_lossy().to_string())
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().to_string())
}
#[tauri::command]
pub fn choose_folder() -> Option<String> {
    rfd::FileDialog::new().set_title("Choose download folder").pick_folder().map(|p| p.to_string_lossy().to_string())
}
#[tauri::command]
pub async fn download(app: AppHandle, state: State<'_, DownloadState>, request: DownloadRequest) -> Result<(), String> {
    validate_url(&request.url)?;
    let playlist = request.mode == "playlist";
    if playlist && !request.url.contains("list=") { return Err("This URL does not contain a playlist.".into()); }
    state.cancelled.store(false, Ordering::SeqCst);
    let exe = tool_path(&app, "yt-dlp.exe")?;
    let ffmpeg = tool_path(&app, "ffmpeg.exe")?;
    let folder = PathBuf::from(&request.folder);
    std::fs::create_dir_all(&folder).map_err(|e| format!("Cannot create download folder: {e}"))?;
    let template = if playlist && request.playlist_folder {
        if request.numbering { "%(playlist_title)s/%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s" }
        else { "%(playlist_title)s/%(title).150B [%(id)s].%(ext)s" }
    } else if playlist && request.numbering {
        "%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s"
    } else { "%(title).150B [%(id)s].%(ext)s" };
    let mut cmd = Command::new(exe);
    cmd.args(["--newline", "--no-color", "--windows-filenames", "--continue", "--retries", "3",
        "--fragment-retries", "3", "--merge-output-format", "mp4", "--ffmpeg-location"])
        .arg(ffmpeg.parent().unwrap_or(&ffmpeg))
        .arg("--output").arg(template).arg("--paths").arg(&folder);
    if playlist { cmd.args(["--yes-playlist", "--ignore-errors"]); } else { cmd.arg("--no-playlist"); }
    if request.quality == "MP3" {
        cmd.args(["-f", "bestaudio/best", "--extract-audio", "--audio-format", "mp3", "--audio-quality", "192"]);
    } else {
        let format = match request.quality.as_str() {
            "1080p" => "bv*[height<=1080]+ba/b[height<=1080]",
            "720p" => "bv*[height<=720]+ba/b[height<=720]",
            "480p" => "bv*[height<=480]+ba/b[height<=480]",
            "360p" => "bv*[height<=360]+ba/b[height<=360]",
            _ => "bv*+ba/b",
        };
        cmd.args(["-f", format]);
    }
    cmd.arg("--progress-template").arg("download:__CLIPNEST_PROGRESS__%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s");
    cmd.arg(&request.url).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| format!("Could not start downloader: {e}"))?;
    let pid = child.id();
    *state.pid.lock().map_err(|_| "Process state is unavailable.")? = pid;
    let stdout = child.stdout.take().ok_or("Missing process stdout")?;
    let stderr = child.stderr.take().ok_or("Missing process stderr")?;
    let app1 = app.clone(); let app2 = app.clone();
    let out_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await { emit_output(&app1, &line); }
    });
    let err_task = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await { emit_output(&app2, &line); }
    });
    let status = child.wait().await.map_err(|e| e.to_string())?;
    let _ = out_task.await; let _ = err_task.await;
    *state.pid.lock().map_err(|_| "Process state is unavailable.")? = None;
    if state.cancelled.load(Ordering::SeqCst) { return Err("Download cancelled.".into()); }
    if status.success() { let _ = app.emit("download-complete", json!({"folder": folder.to_string_lossy()})); Ok(()) }
    else { Err(format!("yt-dlp exited with code {:?}. Check the activity log.", status.code())) }
}
fn emit_output(app: &AppHandle, line: &str) {
    if let Some(data) = line.strip_prefix("__CLIPNEST_PROGRESS__") {
        let p: Vec<&str> = data.split('|').collect();
        let _ = app.emit("download-progress", json!({
            "percent": p.first().unwrap_or(&"0%").trim().trim_end_matches('%').parse::<f64>().unwrap_or(0.0),
            "speed": p.get(1).unwrap_or(&"").trim(), "eta": p.get(2).unwrap_or(&"").trim()
        }));
    } else if !line.trim().is_empty() { let _ = app.emit("download-log", line.to_string()); }
}
#[tauri::command]
pub async fn cancel_download(state: State<'_, DownloadState>) -> Result<(), String> {
    state.cancelled.store(true, Ordering::SeqCst);
    let pid = *state.pid.lock().map_err(|_| "Process state is unavailable.")?;
    if let Some(pid) = pid {
        let status = Command::new("taskkill.exe").args(["/PID", &pid.to_string(), "/T", "/F"]).status().await
            .map_err(|e| format!("Could not stop download: {e}"))?;
        if !status.success() { return Err("Windows could not stop the download process.".into()); }
    }
    Ok(())
}
#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    let p = PathBuf::from(path);
    if p.is_file() {
        Command::new("explorer.exe").arg("/select,").arg(p).spawn().map_err(|e| e.to_string())?;
    } else {
        Command::new("explorer.exe").arg(p).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub fn run() {
    tauri::Builder::default().manage(DownloadState::default())
        .invoke_handler(tauri::generate_handler![preview, download, cancel_download, default_folder, choose_folder, reveal_path])
        .run(tauri::generate_context!()).expect("error while running ClipNest");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_youtube_hosts_are_accepted() {
        assert!(validate_url("https://www.youtube.com/watch?v=abc").is_ok());
        assert!(validate_url("https://youtu.be/abc").is_ok());
        assert!(validate_url("https://youtube.com/playlist?list=abc").is_ok());
        assert!(validate_url("https://example.com/watch?v=abc").is_err());
        assert!(validate_url("file:///C:/private.txt").is_err());
    }
    #[test]
    fn flat_playlist_ids_resolve_to_watch_urls() {
        let item = json!({"id":"abcdefghijk","title":"Test"});
        assert_eq!(video_url(&item), "https://www.youtube.com/watch?v=abcdefghijk");
    }
    #[test]
    fn playlist_estimates_are_based_on_all_durations_and_marked_approximate() {
        let video = json!({"duration": 60, "formats":[{"height":720,"vcodec":"avc1","tbr":1000}]});
        let entries = vec![json!({"duration":60}),json!({"duration":120})];
        let sizes = estimate_sizes(&video,&entries);
        assert_eq!(sizes["720p"]["bytes"].as_u64(), Some(22_500_000));
        assert_eq!(sizes["720p"]["approximate"].as_bool(), Some(true));
        assert_eq!(sizes["MP3"]["bytes"].as_u64(), Some(4_320_000));
    }
}
