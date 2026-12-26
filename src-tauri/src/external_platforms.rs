use super::{
    cached_metadata, chapters_from_metadata, collect_media_files, duplicate_download, hide_console,
    run_ytdlp_command, supports_partial_download, tool_path, unique_output_path,
    validate_downloaded_media, record_download, Chapter, DownloadRequest, DownloadState, MetadataCache,
    PlaylistItem, PreviewResult,
};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, sync::atomic::Ordering, time::Duration};
use tauri::{AppHandle, Emitter, State};
use tokio::{process::Command, time::timeout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExternalPlatform {
    Facebook,
    Dailymotion,
}

fn platform_for_url(url: &str) -> Result<ExternalPlatform, String> {
    let value = url.trim();
    let rest = value.strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .ok_or("Use a complete HTTPS Facebook or Dailymotion URL.")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("")
        .split('@').last().unwrap_or("")
        .split(':').next().unwrap_or("").to_ascii_lowercase();
    if host == "fb.watch" || host == "facebook.com" || host.ends_with(".facebook.com") {
        return Ok(ExternalPlatform::Facebook);
    }
    if host == "dai.ly" || host == "dailymotion.com" || host.ends_with(".dailymotion.com") {
        return Ok(ExternalPlatform::Dailymotion);
    }
    Err("This link is not from a supported Facebook or Dailymotion domain.".into())
}

async fn external_metadata(app: &AppHandle, url: &str, playlist: bool) -> Result<Value, String> {
    let exe = tool_path(app, "yt-dlp.exe")?;
    let deno = tool_path(app, "deno.exe")?;
    let mut cmd = Command::new(exe);
    hide_console(&mut cmd);
    cmd.args(["--dump-single-json", "--skip-download", "--no-warnings", "--no-progress", "--ignore-errors", "--encoding", "UTF-8"]);
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    cmd.arg("--remote-components").arg("ejs:github");
    if playlist { cmd.arg("--flat-playlist"); } else { cmd.arg("--no-playlist"); }
    cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let output = timeout(Duration::from_secs(180), cmd.output()).await
        .map_err(|_| "The platform did not return media details within 3 minutes.".to_string())?
        .map_err(|e| format!("Could not start the media extractor: {e}"))?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().rev().find(|line| line.trim_start().starts_with('{'))
        .ok_or_else(|| {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if detail.is_empty() { "The platform did not return usable media metadata.".into() } else { detail }
        })?;
    serde_json::from_str(line).map_err(|e| format!("Invalid media metadata response: {e}"))
}

fn external_item_url(entry: &Value, fallback: &str) -> String {
    for key in ["webpage_url", "original_url", "url"] {
        if let Some(value) = entry.get(key).and_then(Value::as_str) {
            if value.starts_with("https://") || value.starts_with("http://") {
                return value.to_string();
            }
        }
    }
    fallback.to_string()
}

fn external_size_estimates(info: &Value, entries: &[Value]) -> Value {
    let formats = info.get("formats").and_then(Value::as_array).cloned().unwrap_or_default();
    let duration = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let total_duration = if entries.is_empty() { duration } else {
        entries.iter().map(|entry| entry.get("duration").and_then(Value::as_f64).unwrap_or(0.0)).sum()
    };
    let mut heights: Vec<u64> = formats.iter()
        .filter(|format| format.get("vcodec").and_then(Value::as_str).is_some_and(|codec| codec != "none"))
        .filter_map(|format| format.get("height").and_then(Value::as_u64))
        .filter(|height| *height > 0).collect();
    heights.sort_unstable();
    heights.dedup();
    let mut sizes = serde_json::Map::new();
    for label in std::iter::once("Best".to_string()).chain(heights.into_iter().map(|height| format!("{height}p"))) {
        let cap = label.strip_suffix('p').and_then(|value| value.parse::<u64>().ok()).unwrap_or(u64::MAX);
        let candidate = formats.iter().filter(|format| {
            let codec = format.get("vcodec").and_then(Value::as_str).unwrap_or("none");
            let height = format.get("height").and_then(Value::as_u64).unwrap_or(0);
            codec != "none" && height > 0 && height <= cap
        }).max_by_key(|format| format.get("height").and_then(Value::as_u64).unwrap_or(0));
        let bytes = candidate.and_then(|format| {
            format.get("filesize").or_else(|| format.get("filesize_approx")).and_then(Value::as_u64)
                .or_else(|| format.get("tbr").and_then(Value::as_f64).filter(|rate| *rate > 0.0)
                    .map(|rate| (total_duration * rate * 1000.0 / 8.0) as u64))
        }).unwrap_or(0);
        sizes.insert(label, json!({"bytes":bytes,"approximate":true}));
    }
    sizes.insert("MP3".into(), json!({"bytes":(total_duration * 192000.0 / 8.0) as u64,"approximate":true}));
    Value::Object(sizes)
}

#[tauri::command]
pub(super) async fn preview_external(
    app: AppHandle,
    cache: State<'_, MetadataCache>,
    url: String,
    mode: String,
) -> Result<PreviewResult, String> {
    let platform = platform_for_url(&url)?;
    let want_playlist = mode == "playlist";
    let metadata = external_metadata(&app, &url, want_playlist).await?;
    if let Ok(mut entries) = cache.entries.lock() {
        entries.insert(url.trim().to_string(), (std::time::Instant::now(), metadata.clone()));
    }
    let raw_entries = metadata.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let is_playlist = want_playlist && !raw_entries.is_empty();
    if want_playlist && !is_playlist {
        return Err("The link did not expose a downloadable playlist.".into());
    }
    let first_url = if is_playlist {
        external_item_url(&raw_entries[0], &url)
    } else { url.clone() };
    let video = if is_playlist {
        let first = timeout(Duration::from_secs(45), external_metadata(&app, &first_url, false)).await
            .map_err(|_| "Could not inspect the first item in this playlist.".to_string())??;
        if let Ok(mut entries) = cache.entries.lock() {
            entries.insert(first_url.trim().to_string(), (std::time::Instant::now(), first.clone()));
        }
        first
    } else { metadata.clone() };
    let items = raw_entries.iter().enumerate().map(|(index, entry)| {
        PlaylistItem {
            id: entry.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            index: entry.get("playlist_index").and_then(Value::as_u64).unwrap_or(index as u64 + 1) as usize,
            title: entry.get("title").and_then(Value::as_str).unwrap_or("Untitled video").to_string(),
            duration: entry.get("duration").and_then(Value::as_f64),
            url: external_item_url(entry, &url),
        }
    }).collect::<Vec<_>>();
    let chapters = if is_playlist { Vec::new() } else { chapters_from_metadata(&video) };
    let partial = !is_playlist && supports_partial_download(&video, tool_path(&app, "ffmpeg.exe").is_ok());
    let title = video.get("title").and_then(Value::as_str).unwrap_or("Video").to_string();
    let channel = video.get("channel").or_else(|| video.get("uploader"))
        .and_then(Value::as_str).unwrap_or(match platform {
            ExternalPlatform::Facebook => "Facebook",
            ExternalPlatform::Dailymotion => "Dailymotion",
        }).to_string();
    Ok(PreviewResult {
        title,
        channel,
        duration: video.get("duration").and_then(Value::as_f64),
        thumbnail: video.get("thumbnail").and_then(Value::as_str).map(str::to_string),
        is_playlist,
        playlist_title: metadata.get("title").and_then(Value::as_str).map(str::to_string),
        playlist_count: raw_entries.len(),
        entries: items,
        chapters,
        sizes: external_size_estimates(&video, if is_playlist { &raw_entries } else { &[] }),
        video_url: first_url,
        qualities: super::available_quality_options(&video),
        partial_download_supported: partial,
        chapters_download_supported: false,
    })
}

fn external_format_selector(quality: &str) -> String {
    let cap = quality.strip_suffix('p').and_then(|value| value.parse::<u32>().ok())
        .map(|height| format!("[height<={height}]")).unwrap_or_default();
    format!("bestvideo{cap}+bestaudio/best{cap}/bestvideo+bestaudio/best")
}

#[tauri::command]
pub(super) async fn download_external(
    app: AppHandle,
    state: State<'_, DownloadState>,
    cache: State<'_, MetadataCache>,
    request: DownloadRequest,
) -> Result<Vec<String>, String> {
    platform_for_url(&request.url)?;
    if let Some(files) = duplicate_download(&app, &request)? {
        return Err(format!("This download is already completed. Existing file(s): {}. Change the quality or download section, or explicitly confirm re-download.", files.join("; ")));
    }
    let playlist = request.mode == "playlist";
    if playlist && request.selected_playlist_items.is_empty() {
        return Err("Select at least one playlist item to download.".into());
    }
    if playlist && request.selected_playlist_items.iter().any(|index| *index == 0) {
        return Err("Playlist item indices must start at 1.".into());
    }
    if !playlist && !request.selected_playlist_items.is_empty() {
        return Err("Playlist selections are not valid for a single video.".into());
    }
    if !request.selected_chapters.is_empty() && (playlist || request.start_seconds.is_some() || request.end_seconds.is_some()) {
        return Err("Choose playlist items, chapters, or one custom time range—not multiple modes.".into());
    }
    let has_partial = request.start_seconds.is_some() || request.end_seconds.is_some();
    let metadata = if has_partial || !request.selected_chapters.is_empty() {
        match cached_metadata(&cache, &request.url) {
            Some(cached) => cached,
            None => external_metadata(&app, &request.url, false).await?,
        }
    } else { json!({}) };
    if has_partial || !request.selected_chapters.is_empty() {
        if !supports_partial_download(&metadata, tool_path(&app, "ffmpeg.exe").is_ok()) {
            return Err("This Facebook/Dailymotion item does not support partial downloads.".into());
        }
    }
    let selected_chapters = if request.selected_chapters.is_empty() { Vec::new() } else {
        let available = chapters_from_metadata(&metadata);
        request.selected_chapters.iter().map(|wanted| {
            available.iter().find(|chapter| chapter.index == wanted.index).cloned()
                .ok_or_else(|| format!("Chapter {} is not available for this item.", wanted.index))
        }).collect::<Result<Vec<_>, _>>()?
    };
    if has_partial {
        super::validate_partial_range(
            request.start_seconds,
            request.end_seconds,
            metadata.get("duration").and_then(Value::as_f64),
            playlist,
        )?;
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
    let output_template = if chapters_mode {
        "%(autonumber)02d - %(title).100B [%(id)s] - section.%(ext)s".to_string()
    } else if playlist && request.playlist_folder {
        if request.numbering { "%(playlist_title)s/%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s".to_string() }
        else { "%(playlist_title)s/%(title).150B [%(id)s].%(ext)s".to_string() }
    } else if playlist && request.numbering {
        "%(playlist_index)02d - %(title).150B [%(id)s].%(ext)s".to_string()
    } else { "%(title).150B [%(id)s].%(ext)s".to_string() };
    let output_template = if has_partial {
        let start = super::format_time_label(request.start_seconds.unwrap_or(0.0));
        let end = super::format_time_label(request.end_seconds.unwrap_or(0.0));
        format!("%(title).130B - [{start} - {end}] [%(id)s].%(ext)s")
    } else { output_template };
    let queue_id: String = request.queue_id.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-').take(80).collect();
    let temp_folder = folder.join(if queue_id.is_empty() { format!(".clipnest-external-{}", std::process::id()) } else { format!(".clipnest-external-{queue_id}") });
    let staged_output = temp_folder.join("output");
    let staged_temp = temp_folder.join("temp");
    tokio::fs::create_dir_all(&staged_output).await.map_err(|e| e.to_string())?;
    tokio::fs::create_dir_all(&staged_temp).await.map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&exe);
    hide_console(&mut cmd);
    cmd.args(["--newline", "--no-color", "--encoding", "UTF-8", "--continue", "--retries", "3", "--fragment-retries", "3", "--concurrent-fragments", "4", "--merge-output-format", "mp4", "--ffmpeg-location"])
        .arg(ffmpeg.parent().unwrap_or(&ffmpeg))
        .arg("--output").arg(output_template)
        .arg("--paths").arg(format!("home:{}", staged_output.display()))
        .arg("--paths").arg(format!("temp:{}", staged_temp.display()));
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    cmd.arg("--js-runtimes").arg(format!("deno:{}", deno.display())).arg("--remote-components").arg("ejs:github");
    if playlist {
        cmd.arg("--yes-playlist");
        let mut indices = request.selected_playlist_items.clone();
        indices.sort_unstable();
        indices.dedup();
        cmd.arg("--playlist-items").arg(indices.iter().map(usize::to_string).collect::<Vec<_>>().join(","));
    } else { cmd.arg("--no-playlist"); }
    if chapters_mode {
        for chapter in &selected_chapters {
            cmd.arg("--download-sections").arg(format!("*{:.3}-{:.3}", chapter.start_seconds, chapter.end_seconds));
        }
    } else if let (Some(start), Some(end)) = (request.start_seconds, request.end_seconds) {
        cmd.arg("--download-sections").arg(format!("*{start:.3}-{end:.3}"));
    }
    if request.quality == "MP3" {
        cmd.args(["-f", "bestaudio/best", "--extract-audio", "--audio-format", "mp3", "--audio-quality", "192"]);
    } else {
        cmd.arg("-f").arg(external_format_selector(&request.quality));
    }
    cmd.arg("--progress-template").arg("download:__CLIPNEST_PROGRESS__%(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s");
    cmd.arg(&request.url);
    let _ = app.emit("download-progress", json!({"percent":0.0,"speed":"","eta":"","downloadedBytes":0,"stage":"Downloading external media","currentItem":if playlist {1} else {0},"totalItems":if playlist {request.selected_playlist_items.len()} else {0}}));
    let (success, errors) = match run_ytdlp_command(&app, &state, cmd, 0, staged_output.clone()).await {
        Ok(result) => result,
        Err(error) => { let _ = tokio::fs::remove_dir_all(&temp_folder).await; return Err(error); }
    };
    if state.paused.load(Ordering::SeqCst) { return Err("Download paused; partial files retained for resume.".into()); }
    if state.cancelled.load(Ordering::SeqCst) { let _ = tokio::fs::remove_dir_all(&temp_folder).await; return Err("Download cancelled.".into()); }
    if !success {
        let _ = tokio::fs::remove_dir_all(&temp_folder).await;
        let detail = errors.iter().rev().take(5).cloned().collect::<Vec<_>>().join("\n");
        return Err(if detail.is_empty() { "The platform download failed. The link may be private, restricted, expired, or unsupported.".into() } else { format!("Platform download failed:\n{detail}") });
    }
    let mut files = collect_media_files(&staged_output)?;
    if files.is_empty() {
        let _ = tokio::fs::remove_dir_all(&temp_folder).await;
        return Err("The extractor finished but did not produce a media file.".into());
    }
    files.sort();
    for file in &files {
        if let Err(error) = validate_downloaded_media(file, &ffprobe, request.quality == "MP3", None).await {
            let _ = tokio::fs::remove_dir_all(&temp_folder).await;
            return Err(format!("Downloaded media failed validation: {error}"));
        }
    }
    let mut final_paths = Vec::with_capacity(files.len());
    for file in files {
        let relative = file.strip_prefix(&staged_output).map_err(|e| e.to_string())?.to_path_buf();
        let destination = unique_output_path(folder.join(relative));
        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
        }
        tokio::fs::rename(&file, &destination).await.map_err(|e| format!("Could not move completed media into the destination folder: {e}"))?;
        final_paths.push(destination.to_string_lossy().to_string());
    }
    let _ = tokio::fs::remove_dir_all(&temp_folder).await;
    if let Err(error) = record_download(&app, &request, &final_paths) { let _ = app.emit("download-log", format!("Download completed, but duplicate history could not be saved: {error}")); }
    let _ = app.emit("download-progress", json!({"percent":100.0,"progressKnown":true,"speed":"","eta":"","downloadedBytes":0,"stage":"Download complete"}));
    let _ = app.emit("download-complete", json!({"folder":folder.to_string_lossy(),"files":final_paths}));
    Ok(final_paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_platform_url_validation_accepts_only_supported_hosts() {
        assert_eq!(platform_for_url("https://www.facebook.com/watch/?v=123").unwrap(), ExternalPlatform::Facebook);
        assert_eq!(platform_for_url("https://fb.watch/abc123/").unwrap(), ExternalPlatform::Facebook);
        assert_eq!(platform_for_url("https://www.dailymotion.com/video/x123").unwrap(), ExternalPlatform::Dailymotion);
        assert_eq!(platform_for_url("https://dai.ly/x123").unwrap(), ExternalPlatform::Dailymotion);
        assert!(platform_for_url("https://facebook.com.evil.example/video").is_err());
        assert!(platform_for_url("https://example.com/?url=facebook.com").is_err());
        assert!(platform_for_url("file:///C:/video.mp4").is_err());
    }

    #[test]
    fn external_format_selector_respects_resolution_cap() {
        assert!(external_format_selector("720p").contains("[height<=720]"));
        assert!(external_format_selector("Best").starts_with("bestvideo+bestaudio"));
    }
}
