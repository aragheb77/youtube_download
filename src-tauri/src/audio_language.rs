use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};
use tauri::{AppHandle, Manager};
use tokio::process::Command;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    format_id: String,
    language: String,
    label: String,
    is_original: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDownloadRequest {
    url: String,
    folder: String,
    quality: String,
    format_id: String,
}

fn tool(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let path = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("tools").join(name);
    if path.is_file() { Ok(path) } else { Err(format!("Required tool is missing: {name}. Install or repair the download tools first.")) }
}

fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x08000000);
}

fn is_youtube_url(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    value.starts_with("https://www.youtube.com/") || value.starts_with("https://youtube.com/")
        || value.starts_with("https://m.youtube.com/") || value.starts_with("https://music.youtube.com/")
        || value.starts_with("https://youtu.be/")
}

fn audio_tracks(info: &Value) -> Vec<AudioTrack> {
    // YouTube may expose several audio-only formats for the same logical track
    // (different bitrates/codecs). Group by audio_track.id and retain the
    // highest-bitrate representation so the UI offers one selectable entry.
    let mut grouped: std::collections::BTreeMap<String, (AudioTrack, f64)> = std::collections::BTreeMap::new();
    let Some(formats) = info.get("formats").and_then(Value::as_array) else { return Vec::new(); };
    for format in formats {
        let audio = format.get("acodec").and_then(Value::as_str).unwrap_or("none");
        let video = format.get("vcodec").and_then(Value::as_str).unwrap_or("none");
        if audio == "none" || video != "none" { continue; }
        let Some(id) = format.get("format_id").and_then(Value::as_str) else { continue; };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { continue; }
        let language = format.get("language").and_then(Value::as_str).unwrap_or("").trim();
        let note = format.get("format_note").and_then(Value::as_str).unwrap_or("");
        let track = format.get("audio_track");
        let track_name = track.and_then(|v| v.get("display_name")).and_then(Value::as_str).unwrap_or("").trim();
        let track_id = track.and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").trim();
        let lang = if !language.is_empty() { language.to_string() } else { "und".to_string() };
        // Prefer YouTube's stable track ID. If unavailable, use descriptive
        // metadata; only fall back to format ID when no track identity exists.
        let key = if !track_id.is_empty() {
            format!("track:{track_id}")
        } else if !track_name.is_empty() {
            format!("name:{}:{}", lang.to_ascii_lowercase(), track_name.to_ascii_lowercase())
        } else {
            // Some yt-dlp extractor responses omit audio_track.id and
            // audio_track.display_name. In that case, format_id identifies an
            // encoding, not a logical track. Group by the best available
            // descriptive identity instead of exposing every bitrate/codec.
            let descriptor = if !track_name.is_empty() {
                track_name.to_ascii_lowercase()
            } else if !note.trim().is_empty() {
                note.trim().to_ascii_lowercase()
            } else {
                String::new()
            };
            format!("fallback:{}:{}", lang.to_ascii_lowercase(), descriptor)
        };
        // Language equality alone cannot identify the original: a dubbed or
        // commentary track may use the same language. Require explicit track metadata.
        let original = note.to_ascii_lowercase().contains("original")
            || track_name.to_ascii_lowercase().contains("original");
        let label = if !track_name.is_empty() {
            if lang == "und" { track_name.to_string() } else { format!("{track_name} · {lang}") }
        } else if lang == "und" { format!("Audio track ({id})") } else { lang.clone() };
        let abr = format.get("abr").and_then(Value::as_f64).unwrap_or(0.0);
        let candidate = AudioTrack { format_id: id.to_string(), language: lang, label, is_original: original };
        match grouped.get_mut(&key) {
            Some((existing, best_abr)) if abr > *best_abr => {
                *existing = candidate;
                *best_abr = abr;
            }
            None => { grouped.insert(key, (candidate, abr)); }
            _ => {}
        }
    }
    let mut tracks: Vec<AudioTrack> = grouped.into_values().map(|(track, _)| track).collect();
    tracks.sort_by(|a,b| b.is_original.cmp(&a.is_original).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
    tracks
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn groups_multiple_formats_for_one_audio_track_and_keeps_highest_bitrate() {
        let info = json!({
            "language": "en-US",
            "formats": [
                {"format_id":"251","acodec":"opus","vcodec":"none","language":"en-US","abr":128.0,"audio_track":{"id":"original","display_name":"Original audio"}},
                {"format_id":"250","acodec":"opus","vcodec":"none","language":"en-US","abr":64.0,"audio_track":{"id":"original","display_name":"Original audio"}},
                {"format_id":"140","acodec":"aac","vcodec":"none","language":"ar","abr":128.0,"audio_track":{"id":"arabic","display_name":"Arabic"}},
                {"format_id":"137","acodec":"avc1","vcodec":"avc1","language":"en-US","abr":192.0}
            ]
        });
        let tracks = audio_tracks(&info);
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().any(|track| track.format_id == "251" && track.is_original));
        assert!(tracks.iter().any(|track| track.format_id == "140" && !track.is_original));
    }

    #[test]
    fn groups_same_language_formats_when_track_identity_metadata_is_missing() {
        let info = json!({
            "formats": [
                {"format_id":"251","acodec":"opus","vcodec":"none","language":"en-US","abr":128.0,"format_note":"Original audio"},
                {"format_id":"250","acodec":"opus","vcodec":"none","language":"en-US","abr":64.0,"format_note":"Original audio"},
                {"format_id":"140","acodec":"aac","vcodec":"none","language":"ar","abr":128.0},
                {"format_id":"141","acodec":"opus","vcodec":"none","language":"ar","abr":96.0}
            ]
        });
        let tracks = audio_tracks(&info);
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().any(|track| track.format_id == "251"));
        assert!(tracks.iter().any(|track| track.language == "ar"));
    }

    #[test]
    fn keeps_distinct_audio_track_ids_even_when_language_matches() {
        let info = json!({
            "formats": [
                {"format_id":"251","acodec":"opus","vcodec":"none","language":"en-US","abr":128.0,"audio_track":{"id":"original","display_name":"Original audio"}},
                {"format_id":"140","acodec":"aac","vcodec":"none","language":"en-US","abr":128.0,"audio_track":{"id":"commentary","display_name":"Commentary"}}
            ]
        });
        let tracks = audio_tracks(&info);
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().any(|track| track.label.contains("Original audio")));
        assert!(tracks.iter().any(|track| track.label.contains("Commentary")));
    }
}

#[tauri::command]
pub async fn inspect_audio_tracks(app: AppHandle, url: String) -> Result<Vec<AudioTrack>, String> {
    if !is_youtube_url(&url) { return Err("Audio language selection currently supports YouTube videos only.".into()); }
    let yt = tool(&app, "yt-dlp.exe")?;
    let deno = tool(&app, "deno.exe")?;
    let mut command = Command::new(yt);
    hide_console(&mut command);
    command.args(["--no-warnings", "--dump-single-json", "--no-playlist", "--js-runtimes"])
        .arg(format!("deno:{}", deno.display())).args(["--remote-components", "ejs:github", &url]);
    let output = tokio::time::timeout(Duration::from_secs(120), command.output()).await
        .map_err(|_| "Audio track inspection timed out.".to_string())?
        .map_err(|e| format!("Could not start audio track inspection: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let info: Value = serde_json::from_slice(&output.stdout).map_err(|e| format!("Could not parse audio track metadata: {e}"))?;
    Ok(audio_tracks(&info))
}

#[tauri::command]
pub async fn download_with_audio_language(app: AppHandle, request: AudioDownloadRequest) -> Result<Vec<String>, String> {
    if !is_youtube_url(&request.url) { return Err("Audio language selection currently supports YouTube videos only.".into()); }
    if request.format_id.is_empty() || !request.format_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err("The selected audio track identifier is invalid.".into());
    }
    let yt = tool(&app, "yt-dlp.exe")?;
    let deno = tool(&app, "deno.exe")?;
    let ffmpeg = tool(&app, "ffmpeg.exe")?;
    let folder = PathBuf::from(&request.folder);
    tokio::fs::create_dir_all(&folder).await.map_err(|e| format!("Could not create download folder: {e}"))?;
    let quality = match request.quality.as_str() {
        "Best" | "" => String::new(),
        value if value.strip_suffix('p').and_then(|v| v.parse::<u32>().ok()).is_some() => value.strip_suffix('p').unwrap_or_default().to_string(),
        _ => return Err("Unsupported video quality for audio-language download.".into()),
    };
    let video_selector = if quality.is_empty() { "bestvideo".to_string() } else { format!("bestvideo[height<={quality}]") };
    let selector = format!("{video_selector}+{}", request.format_id);
    let template = folder.join("%(title).180B [%(id)s].%(ext)s");
    let mut command = Command::new(yt);
    hide_console(&mut command);
    command.arg("--no-warnings").arg("--no-playlist").arg("--newline")
        .arg("--js-runtimes").arg(format!("deno:{}", deno.display()))
        .arg("--remote-components").arg("ejs:github")
        .arg("--ffmpeg-location").arg(ffmpeg)
        .arg("--format").arg(selector)
        .arg("--merge-output-format").arg("mkv")
        .arg("--print").arg("after_move:filepath")
        .arg("--output").arg(template)
        .arg("--").arg(&request.url);
    let output = tokio::time::timeout(Duration::from_secs(60 * 60), command.output()).await
        .map_err(|_| "Audio-language download timed out after one hour.".to_string())?
        .map_err(|e| format!("Could not start audio-language download: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let files: Vec<String> = stdout.lines().map(str::trim).filter(|line| !line.is_empty())
        .filter(|line| PathBuf::from(line).is_file()).map(str::to_string).collect();
    if files.is_empty() {
        return Err("yt-dlp completed without reporting a merged output file; verify the destination folder.".into());
    }
    Ok(files)
}
