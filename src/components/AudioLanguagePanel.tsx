import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Track = { formatId: string; language: string; label: string; isOriginal: boolean };
type Props = { url: string; lang: "ar" | "en"; selected: string | null; onSelect: (formatId: string | null) => void };

export default function AudioLanguagePanel({ url, lang, selected, onSelect }: Props) {
  const [tracks, setTracks] = useState<Track[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    setTracks([]); onSelect(null); setError("");
    if (!url.trim()) return;
    setLoading(true);
    invoke<Track[]>("inspect_audio_tracks", { url }).then(result => {
      if (!active) return;
      setTracks(result);
      if (result.length > 1) onSelect(result[0].formatId);
    }).catch(reason => { if (active) setError(String(reason)); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [url, lang]);
  if (loading) return <section className="card audio-language-card"><p>{lang === "ar" ? "جاري فحص المسارات الصوتية…" : "Checking available audio tracks…"}</p></section>;
  if (!tracks.length) return error ? <section className="card audio-language-card"><p className="inline-error">{error}</p></section> : null;
  return <section className="card audio-language-card">
    <div className="section-heading"><div className="section-icon">♫</div><div><h2>{lang === "ar" ? "لغة الصوت / الدبلجة" : "Audio language / dubbing"}</h2><p>{lang === "ar" ? "اختار مسار الصوت اللي هيتضاف لطلب التنزيل العادي." : "Choose the audio track for the normal download request."}</p></div></div>
    <label className="audio-language-label">{lang === "ar" ? "المسار الصوتي" : "Audio track"}
      <select value={selected || ""} onChange={event => onSelect(event.target.value || null)}>
        <option value="">{lang === "ar" ? "الصوت الافتراضي" : "Default audio"}</option>
        {tracks.map(track => <option key={track.formatId} value={track.formatId}>{track.isOriginal ? (lang === "ar" ? "الصوت الأصلي — " : "Original audio — ") : ""}{track.label}</option>)}
      </select>
    </label>
    <small>{lang === "ar" ? "التنزيل هيتم من خلال قائمة التنزيل الحالية، مع نفس Progress وPause وCancel ودعم الفصول وتحديد المدة." : "Downloads use the existing queue, progress, pause, cancel, chapter and time-range pipeline."}</small>
  </section>;
}
