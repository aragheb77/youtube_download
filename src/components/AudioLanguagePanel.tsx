import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Track = { formatId: string; language: string; label: string; isOriginal: boolean };
type Props = { url: string; folder: string; quality: string; lang: "ar" | "en" };

export default function AudioLanguagePanel({ url, folder, quality, lang }: Props) {
  const [tracks, setTracks] = useState<Track[]>([]);
  const [selected, setSelected] = useState("");
  const [loading, setLoading] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let active = true;
    setTracks([]); setSelected(""); setMessage(""); setError("");
    if (!url.trim()) return;
    setLoading(true);
    invoke<Track[]>("inspect_audio_tracks", { url }).then(result => {
      if (!active) return;
      setTracks(result);
      if (result.length) setSelected(result[0].formatId);
      if (!result.length) setMessage(lang === "ar" ? "لم يتم العثور على مسارات صوت منفصلة قابلة للاختيار لهذا الفيديو." : "No separately selectable audio tracks were found for this video.");
    }).catch(reason => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [url, lang]);

  async function downloadSelected() {
    if (!selected || !folder || !quality || quality === "MP3") return;
    setDownloading(true); setError(""); setMessage("");
    try {
      const files = await invoke<string[]>("download_with_audio_language", {
        request: { url, folder, quality, formatId: selected }
      });
      setMessage(lang === "ar" ? `اكتمل التنزيل: ${files.length} ملف` : `Download completed: ${files.length} file(s)`);
    } catch (reason) { setError(String(reason)); }
    finally { setDownloading(false); }
  }

  return <section className="card audio-language-card">
    <div className="section-heading">
      <div className="section-icon">♫</div>
      <div><h2>{lang === "ar" ? "لغة الصوت / الدبلجة" : "Audio language / dubbing"}</h2>
      <p>{lang === "ar" ? "اختار مسار الصوت الفعلي المتاح على YouTube، مش الترجمة." : "Select an actual YouTube audio track, not subtitles."}</p></div>
    </div>
    {loading ? <p>{lang === "ar" ? "جاري فحص المسارات الصوتية…" : "Checking available audio tracks…"}</p> :
      tracks.length > 0 ? <>
        <label className="audio-language-label">{lang === "ar" ? "المسار الصوتي المتاح" : "Available audio track"}
          <select value={selected} onChange={event => setSelected(event.target.value)} disabled={downloading}>
            {tracks.map(track => <option key={track.formatId} value={track.formatId}>{track.isOriginal ? (lang === "ar" ? "الصوت الأصلي — " : "Original audio — ") : ""}{track.label}</option>)}
          </select>
        </label>
        <button type="button" className="install-tools-btn" onClick={downloadSelected} disabled={!selected || !folder || !quality || quality === "MP3" || downloading}>
          {downloading ? (lang === "ar" ? "جاري التنزيل…" : "Downloading…") : (lang === "ar" ? "تنزيل باللغة المختارة" : "Download selected audio")}
        </button>
      </> : null}
    {message && <p className="audio-language-message" role="status">{message}</p>}
    {error && <p className="inline-error" role="alert">{error}</p>}
    <small>{lang === "ar" ? "المسار ده مستقل عن قائمة التنزيل الحالية، والتنزيل الجزئي والفصول غير مدعومين في المسار الجديد حاليًا." : "This is separate from the existing download queue. Custom ranges and chapters are not yet supported by this new path."}</small>
  </section>;
}
