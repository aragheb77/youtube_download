import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { readText } from "@tauri-apps/plugin-clipboard-manager";
import { ArrowDownToLine, Check, Clipboard, Clock3, Download, ExternalLink, FolderOpen, Globe2, Link2, ListVideo, LoaderCircle, Play, ShieldCheck, Sparkles, Video, X, Youtube, Sun, Moon } from "lucide-react";

type Mode = "single" | "playlist";
type Lang = "en" | "ar";
type Theme = "light" | "dark";
type Item = { id: string; index: number; title: string; duration?: number; url: string };
type Chapter = { index: number; title: string; start_seconds: number; end_seconds: number };
type Preview = { partial_download_supported:boolean; title: string; channel: string; duration?: number; thumbnail?: string; is_playlist: boolean; playlist_title?: string; playlist_count: number; entries: Item[]; chapters: Chapter[]; sizes: Record<string,{bytes:number;approximate:boolean}>; video_url: string };
const t = {
  en: {brand:"ClipNest",tagline:"A calmer way to save your videos",single:"Single video",playlist:"Playlist",url:"YouTube link",paste:"Paste",preview:"Content preview",loading:"Getting your preview…",pasteHint:"Paste a video or playlist link to see details and quality estimates.",quality:"Quality",folder:"Save to",choose:"Choose folder",listFolder:"Create playlist folder",numbering:"Prefix files with playlist order",start:"Download",cancel:"Cancel download",ready:"Ready when you are",previewError:"Could not load preview",size:"Estimated size",approx:"approx.",playlistCount:"videos",more:"Playlist videos",first:"First video preview",done:"Download complete",doneMsg:"Your files have been saved.",browse:"Browse downloaded files",ok:"OK",busy:"Downloading",speed:"Speed",eta:"Time left",dataTransferred:"Media downloaded",legal:"Only download content you own or are authorized to save.",confirmCancel:"Stop the current download?",invalid:"Enter a valid YouTube link.",chooseQuality:"Choose a quality",singleHint:"One video will be downloaded.",playlistHint:"The playlist will be downloaded in order.",totalEstimate:"Playlist total estimate",selectAll:"Select all",deselectAll:"Deselect all",selectedCount:"selected",chapterMode:"Choose chapters",customRange:"Custom time range",chapters:"Video chapters",waiting:"Waiting for link",failed:"Download failed",language:"Switch language",setupTitle:"Set up download engine",setupText:"ClipNest automatically checks and installs missing or outdated tools on first launch, then keeps them locally.",installTools:"Install required tools",installingTools:"Installing tools…",toolProgress:"Tool setup",sizeNote:"Estimates vary with encoding and source quality.",themeLight:"Light mode",themeDark:"Dark mode" },
  ar: {brand:"ClipNest",tagline:"طريقة أبسط لحفظ الفيديوهات",single:"فيديو واحد",playlist:"قائمة تشغيل",url:"رابط YouTube",paste:"لصق",preview:"معاينة المحتوى",loading:"جاري جلب المعاينة…",pasteHint:"الصق رابط فيديو أو قائمة تشغيل لعرض التفاصيل وتقدير الأحجام.",quality:"الجودة",folder:"الحفظ في",choose:"اختيار مجلد",listFolder:"إنشاء مجلد باسم القائمة",numbering:"إضافة رقم ترتيب لاسم الملف",start:"بدء التنزيل",cancel:"إلغاء التنزيل",ready:"جاهز للتنزيل",previewError:"تعذر تحميل المعاينة",size:"الحجم المتوقع",approx:"تقريبي",playlistCount:"فيديو",more:"فيديوهات القائمة",first:"معاينة أول فيديو",done:"اكتمل التنزيل",doneMsg:"تم حفظ الملفات بنجاح.",browse:"استعراض الملفات",ok:"موافق",busy:"جاري التنزيل",speed:"السرعة",eta:"الوقت المتبقي",dataTransferred:"البيانات المنزلة",legal:"نزّل المحتوى اللي تملكه أو عندك إذن بحفظه فقط.",confirmCancel:"هل تريد إيقاف التنزيل الحالي؟",invalid:"أدخل رابط YouTube صحيح.",chooseQuality:"اختيار الجودة",singleHint:"سيتم تنزيل فيديو واحد.",playlistHint:"سيتم تنزيل القائمة بالترتيب.",totalEstimate:"إجمالي القائمة التقريبي",selectAll:"تحديد الكل",deselectAll:"إلغاء تحديد الكل",selectedCount:"محدد",chapterMode:"اختيار الفصول",customRange:"تحديد وقت يدوي",chapters:"فصول الفيديو",waiting:"بانتظار الرابط",failed:"فشل التنزيل",language:"تغيير اللغة",setupTitle:"تجهيز محرك التنزيل",setupText:"ClipNest بيثبّت الأدوات الناقصة أو القديمة تلقائيًا عند أول تشغيل، وبيحتفظ بيها محليًا بعد التحقق منها.",installTools:"تثبيت الأدوات المطلوبة",installingTools:"جاري تثبيت الأدوات…",toolProgress:"تجهيز الأدوات",sizeNote:"الأحجام تقديرية وبتختلف حسب الترميز وجودة المصدر.",themeLight:"الوضع الفاتح",themeDark:"الوضع الداكن" }
};
const qualities = [{id:"Best",label:"Best available"},{id:"1080p",label:"1080p"},{id:"720p",label:"720p"},{id:"480p",label:"480p"},{id:"360p",label:"360p"},{id:"MP3",label:"MP3 audio"}];
const fmtSize = (n?:number) => !n || n <= 0 ? "—" : n >= 1024**3 ? (n/1024**3).toFixed(2)+" GB" : (n/1024**2).toFixed(1)+" MB";
const fmtDuration = (s?:number) => { if (!s || !Number.isFinite(s)) return "—"; const h=Math.floor(s/3600),m=Math.floor((s%3600)/60),sec=Math.floor(s%60); return h ? `${h}:${String(m).padStart(2,"0")}:${String(sec).padStart(2,"0")}` : `${m}:${String(sec).padStart(2,"0")}`; };

export default function App() {
  const [lang,setLang]=useState<Lang>(navigator.language.toLowerCase().startsWith("ar")?"ar":"en"), [mode,setMode]=useState<Mode>("single");
  const [theme,setTheme]=useState<Theme>(()=>localStorage.getItem("clipnest-theme")==="dark"?"dark":"light");
  const [url,setUrl]=useState(""), [preview,setPreview]=useState<Preview|null>(null), [previewBusy,setPreviewBusy]=useState(false), [previewError,setPreviewError]=useState("");
  const [quality,setQuality]=useState(""), [partialEnabled,setPartialEnabled]=useState(false), [partialStart,setPartialStart]=useState("00:00:00"), [partialEnd,setPartialEnd]=useState(""), [sectionMode,setSectionMode]=useState<"range"|"chapters">("range"), [selectedChapters,setSelectedChapters]=useState<number[]>([]), [selectedPlaylistItems,setSelectedPlaylistItems]=useState<number[]>([]), [folder,setFolder]=useState(""), [defaultFolder,setDefaultFolder]=useState(""), [playlistFolder,setPlaylistFolder]=useState(true), [numbering,setNumbering]=useState(true);
  const [busy,setBusy]=useState(false), [progress,setProgress]=useState(0), [progressStage,setProgressStage]=useState(""), [speed,setSpeed]=useState(""), [eta,setEta]=useState(""), [downloadedBytes,setDownloadedBytes]=useState(0);
  const [toolsReady,setToolsReady]=useState<boolean|null>(null), [toolsBusy,setToolsBusy]=useState(false), [toolsProgress,setToolsProgress]=useState(0), [toolsStage,setToolsStage]=useState(""), [toolsError,setToolsError]=useState("");
  const [completed,setCompleted]=useState(false), [downloadSuccess,setDownloadSuccess]=useState(false), [completedFolder,setCompletedFolder]=useState("");
  const text=t[lang], rtl=lang==="ar";
  const sizeMap=preview?.sizes||{};
  const parseTime=(value:string)=>{if(!/^\d{2}:\d{2}:\d{2}$/.test(value))return NaN;const [h,m,sec]=value.split(":").map(Number);if(m>59||sec>59)return NaN;return h*3600+m*60+sec;};
  const maskTime=(value:string)=>{const digits=value.replace(/\D/g,"").slice(0,6);return digits.length>4?`${digits.slice(0,2)}:${digits.slice(2,4)}:${digits.slice(4)}`:digits.length>2?`${digits.slice(0,2)}:${digits.slice(2)}`:digits;};
  const timeValue=(seconds?:number)=>{if(seconds===undefined||!Number.isFinite(seconds))return "";const n=Math.max(0,Math.floor(seconds)),h=Math.floor(n/3600),m=Math.floor((n%3600)/60),sec=n%60;return `${String(h).padStart(2,"0")}:${String(m).padStart(2,"0")}:${String(sec).padStart(2,"0")}`;};
  const partialStartSeconds=parseTime(partialStart), partialEndSeconds=parseTime(partialEnd);
  // Keep the range editable while users are entering either endpoint. Validation
  // becomes blocking only after both fields contain a complete time value.
  const partialRangeComplete=partialStart.trim().length>0&&partialEnd.trim().length>0
    &&Number.isFinite(partialStartSeconds)&&Number.isFinite(partialEndSeconds);
  const partialRangeValid=!partialEnabled||sectionMode==="chapters"||(partialRangeComplete
    &&partialEndSeconds>partialStartSeconds
    &&(!preview?.duration||partialEndSeconds<=preview.duration));
  const validUrl=/^https:\/\/(www\.|m\.|music\.)?(youtube\.com|youtu\.be)\//i.test(url.trim());
  useEffect(()=>{ document.documentElement.dataset.theme=theme; localStorage.setItem("clipnest-theme",theme); },[theme]);
  useEffect(()=>{ invoke<string>("default_folder").then(v=>{setDefaultFolder(v);setFolder(v);}).catch(()=>{}); invoke<boolean>("tools_status").then(setToolsReady).catch(()=>setToolsReady(false)); },[]);
  useEffect(()=>{ let unlisten: (()=>void)[]=[]; let mounted=true;
    Promise.all([
      listen<any>("download-progress",e=>{if(!mounted)return;setProgress(Math.min(100,Math.max(0,e.payload.percent||0)));setProgressStage(e.payload.stage||"");setSpeed(e.payload.speed||"");setEta(e.payload.eta||"");setDownloadedBytes(e.payload.downloadedBytes||0);}),
      listen<any>("tools-progress",e=>{if(mounted){setToolsProgress(Math.min(100,e.payload.percent||0));setToolsStage(e.payload.stage||text.toolProgress);}}),
      listen<boolean>("tools-installed",()=>{if(mounted){setToolsReady(true);setToolsBusy(false);setToolsProgress(100);}})
    ]).then(fn=>{unlisten=fn;});
    return ()=>{mounted=false;unlisten.forEach(f=>f());};
  },[]);
  useEffect(()=>{ if(!toolsReady){setPreview(null);setPreviewBusy(false);return;} const value=url.trim(); if(!value){setPreview(null);setPreviewError("");setPreviewBusy(false);return;}
    if(!validUrl){setPreview(null);setPreviewError("");setPreviewBusy(false);return;}
    setPreview(null);setPreviewBusy(true);setPreviewError("");
    let live=true; const timer=window.setTimeout(()=>{
      invoke<Preview>("preview",{url:value,mode}).then(data=>{if(live){setPreview(data);setPartialEnabled(false);setPartialStart("00:00:00");setPartialEnd(data.duration?timeValue(data.duration):"");setSectionMode("range");setSelectedChapters(data.chapters?.map(c=>c.index)||[]);setSelectedPlaylistItems(data.entries?.map(i=>i.index)||[]);setPreviewBusy(false);}}).catch(err=>{if(live){setPreviewError(String(err));setPreviewBusy(false);}});
    },450);
    return ()=>{live=false;window.clearTimeout(timer);};
  },[url,mode,validUrl,toolsReady]);
  const playlistItems=useMemo(()=>preview?.entries||[],[preview]);
  function changeUrl(value:string){if(value!==url){setDownloadSuccess(false);setCompleted(false);setProgress(0);setSpeed("");setEta("");setDownloadedBytes(0);setQuality("");setPartialEnabled(false);setPartialStart("00:00:00");setPartialEnd("");setSectionMode("range");setSelectedChapters([]);setSelectedPlaylistItems([]);setPlaylistFolder(true);setNumbering(true);setFolder(defaultFolder);}setUrl(value);}
  async function paste(){try{const value=await readText();if(value)changeUrl(value.trim());}catch{setPreviewError("Clipboard access was blocked. Paste with Ctrl+V.");}}
  async function pickFolder(){try{const value=await invoke<string|null>("choose_folder");if(value)setFolder(value);}catch(e){setPreviewError(String(e));}}
  async function installTools(force=false){
    const toolsWereReady=toolsReady===true;
    setToolsBusy(true); setToolsReady(false); setToolsProgress(0); setToolsError("");
    try { await invoke("install_tools",{force}); setToolsReady(true); }
    catch(e) {
      setToolsError(String(e));
      // A failed update can leave a mixed toolset. Re-check the actual binaries
      // instead of restoring a stale optimistic UI state.
      try { setToolsReady(await invoke<boolean>("tools_status")); }
      catch { setToolsReady(false); }
    }
    finally { setToolsBusy(false); }
  }
  async function reinstallTools(){
    if(toolsReady===true&&!window.confirm(lang==="ar"?"أدوات التنزيل موجودة وتعمل بالفعل. موافق لإعادة تنزيل وتثبيت yt-dlp وFFmpeg وDeno، أو إلغاء للاحتفاظ بالنسخ الحالية.":"Download tools are already installed and working. Choose OK to download and reinstall yt-dlp, FFmpeg and Deno, or Cancel to keep the current tools.")) return;
    await installTools(true);
  }
  async function startDownload(){
    if(!toolsReady){setToolsError("Install the required tools before downloading.");return;}
    if(!validUrl){setPreviewError(text.invalid);return;}
    if(mode==="playlist"&&selectedPlaylistItems.length===0){setPreviewError(lang==="ar"?"اختار فيديو واحد على الأقل من القائمة.":"Select at least one playlist item to download.");return;}
    if(!quality){setPreviewError(text.chooseQuality);return;}
    if(partialEnabled&&(!preview?.partial_download_supported||mode!=="single"||!partialRangeValid||(sectionMode==="chapters"&&selectedChapters.length===0))){setPreviewError(lang==="ar"?"أدخل وقت بداية ونهاية صحيحين. النهاية لازم تكون بعد البداية وداخل مدة الفيديو.":"Enter a valid start and end time. End must be after start and within the video duration.");return;}
    if(mode==="playlist"&&!url.includes("list=")){setPreviewError(text.invalid);return;}
    if(!folder){await pickFolder();return;}
    setBusy(true);setDownloadSuccess(false);setProgress(0);setProgressStage(lang==="ar"?"جاري تجهيز التنزيل":"Preparing download");setSpeed("");setEta("");setDownloadedBytes(0);setPreviewError("");
    try{await invoke("download",{request:{url:url.trim(),mode,quality,folder,playlistFolder:mode==="playlist"&&playlistFolder,numbering:mode==="playlist"&&numbering,startSeconds:partialEnabled&&sectionMode==="range"?partialStartSeconds:null,endSeconds:partialEnabled&&sectionMode==="range"?partialEndSeconds:null,selectedPlaylistItems:mode==="playlist"?selectedPlaylistItems:[],selectedChapters:partialEnabled&&sectionMode==="chapters"?(preview?.chapters||[]).filter(c=>selectedChapters.includes(c.index)):[]}});
      setProgress(100);setDownloadSuccess(true);setCompletedFolder(folder);setCompleted(true);
    }catch(e){const message=String(e);if(message.toLowerCase().includes("cancelled")){setPreviewError("Download stopped.");}else{setPreviewError(message);}}
    finally{setBusy(false);}
  }
  async function cancel(){if(!window.confirm(text.confirmCancel))return;try{await invoke("cancel_download");}catch(e){setPreviewError(String(e));}}
  async function browse(){try{await invoke("reveal_path",{path:completedFolder});}catch(e){setPreviewError(String(e));}}
  return <div className={`app ${rtl?"rtl":"ltr"}`} dir={rtl?"rtl":"ltr"} data-theme={theme}>
    <header className="topbar"><div className="brand"><div className="brand-mark"><Play size={18} fill="currentColor"/></div><div><div className="brand-name">{text.brand}<span className="brand-dot">.</span></div><div className="brand-sub">{text.tagline}</div></div></div>
      <div className="topbar-actions"><button className="theme-toggle" title={theme==="light"?text.themeDark:text.themeLight} aria-label={theme==="light"?text.themeDark:text.themeLight} onClick={()=>setTheme(x=>x==="light"?"dark":"light")}>{theme==="light"?<Moon size={16}/>:<Sun size={16}/>}<span>{theme==="light"?text.themeDark:text.themeLight}</span></button><button className="language" title={text.language} onClick={()=>setLang(x=>x==="en"?"ar":"en")}><Globe2 size={16}/><span>{lang==="en"?"عربي":"EN"}</span></button></div>
    </header>
    <main className="shell">
      <section className="mode-switch" aria-label="Download mode">
        <button className={mode==="single"?"mode active":"mode"} onClick={()=>setMode("single")} disabled={busy}><Video size={17}/>{text.single}</button>
        <button className={mode==="playlist"?"mode active":"mode"} onClick={()=>setMode("playlist")} disabled={busy}><ListVideo size={17}/>{text.playlist}</button>
        <span className="mode-hint">{mode==="single"?text.singleHint:text.playlistHint}</span>
      </section>
      {toolsReady===false&&<section className="card tools-setup"><div className="setup-mark"><ShieldCheck size={22}/></div><div className="setup-copy"><h2>{text.setupTitle}</h2><p>{text.setupText}</p>{toolsError&&<div className="inline-error">{toolsError}</div>}{toolsBusy&&<div className="setup-progress"><div className="progress-top"><span>{toolsStage||text.installingTools}</span><strong>{Math.round(toolsProgress)}%</strong></div><div className="progress-track"><div className="progress-fill" style={{width:`${toolsProgress}%`}}/></div></div>}</div><button className="install-tools-btn" onClick={()=>installTools(false)} disabled={toolsBusy}>{toolsBusy?<LoaderCircle size={16} className="spin"/>:<Download size={16}/>}{toolsBusy?text.installingTools:text.installTools}</button></section>}
      {toolsReady===true&&<div className="tools-maintenance"><button className="install-tools-btn secondary" onClick={reinstallTools} disabled={toolsBusy||busy}>{toolsBusy?<LoaderCircle size={15} className="spin"/>:<ShieldCheck size={15}/>} {lang==="ar"?"إعادة تثبيت أدوات التنزيل":"Reinstall download tools"}</button></div>}
      <section className="card link-card">
        <div className="section-heading"><div className="section-icon"><Link2 size={17}/></div><div><h2>{text.url}</h2><p>{text.pasteHint}</p></div></div>
        <div className="url-input-row"><input value={url} onChange={e=>changeUrl(e.target.value)} placeholder="https://www.youtube.com/watch?v=…" spellCheck={false} disabled={busy}/><button className="paste-btn" onClick={paste} disabled={busy}><Clipboard size={16}/>{text.paste}</button></div>
      </section>
      <section className="card preview-card">
        <div className="card-heading"><h2>{text.preview}</h2>{preview?.is_playlist&&<span className="pill"><ListVideo size={13}/>{preview.playlist_count} {text.playlistCount}</span>}</div>
        {previewBusy?<div className="preview-loading"><div className="skeleton thumb-skeleton"/><div className="skeleton-lines"><i/><i/><i/></div><span><LoaderCircle size={15} className="spin"/>{text.loading}</span></div>
        :preview?<div className="preview-content"><div className="thumb-wrap">{preview.thumbnail?<img src={preview.thumbnail} alt="" />:<div className="thumb-placeholder"><Play size={30} fill="currentColor"/></div>}<span className="duration">{fmtDuration(preview.duration)}</span></div><div className="preview-meta"><div className="eyebrow">{preview.is_playlist?text.first:text.preview}</div><h3>{preview.title}</h3><p>{preview.channel||"YouTube"}</p>{preview.is_playlist&&<div className="playlist-title"><ListVideo size={15}/>{preview.playlist_title||text.playlist}</div>}</div></div>
        :<div className="empty-preview"><div className="empty-icon"><Youtube size={30}/></div><div><strong>{previewError?text.previewError:text.waiting}</strong><p>{previewError||text.pasteHint}</p></div></div>}
        {previewError&&!previewBusy&&<div className="inline-error"><X size={14}/>{previewError}</div>}{downloadSuccess&&<div className="download-success"><Check size={15}/>{text.doneMsg}</div>}
      </section>
      {mode==="single"&&preview&&preview.partial_download_supported&&<section className="card partial-card"><div className="section-heading"><div className="section-icon"><Clock3 size={17}/></div><div><h2>{lang==="ar"?"تنزيل جزء من الفيديو":"Download a section"}</h2><p>{lang==="ar"?"اختياري — بيظهر للفيديوهات اللي بتدعم التنزيل الجزئي فقط":"Optional — available only when this video supports section downloads"}</p></div></div><label className="check-row"><input type="checkbox" checked={partialEnabled} onChange={e=>setPartialEnabled(e.target.checked)} disabled={busy}/><span>{lang==="ar"?"تفعيل التنزيل الجزئي":"Enable partial download"}</span></label>{partialEnabled&&<div className="partial-options"><div className="section-mode-select"><button type="button" className={sectionMode==="range"?"active":""} onClick={()=>setSectionMode("range")}>{text.customRange}</button>{preview.chapters?.length>0&&<button type="button" className={sectionMode==="chapters"?"active":""} onClick={()=>setSectionMode("chapters")}>{text.chapterMode}</button>}</div>{sectionMode==="range"?<div className="partial-range"><label>{lang==="ar"?"من":"Start"}<input type="text" inputMode="numeric" maxLength={8} autoComplete="off" autoCapitalize="off" spellCheck={false} dir="ltr" aria-label={lang==="ar"?"وقت البداية":"Start time"} value={partialStart} onChange={e=>setPartialStart(maskTime(e.currentTarget.value))} onFocus={e=>e.currentTarget.select()} placeholder="00:00:00" disabled={busy}/></label><label>{lang==="ar"?"إلى":"End"}<input type="text" inputMode="numeric" maxLength={8} autoComplete="off" autoCapitalize="off" spellCheck={false} dir="ltr" aria-label={lang==="ar"?"وقت النهاية":"End time"} value={partialEnd} onChange={e=>setPartialEnd(maskTime(e.currentTarget.value))} onFocus={e=>e.currentTarget.select()} placeholder="00:05:00" disabled={busy}/></label><small>{lang==="ar"?"صيغة ثابتة HH:MM:SS — أرقام فقط. حجم الجزء تقريبي.":"Fixed HH:MM:SS format — digits only. Partial size is an estimate."}</small>{partialRangeComplete&&!partialRangeValid&&<div className="inline-error">{lang==="ar"?"راجع الوقت؛ النهاية لازم تكون بعد البداية وداخل مدة الفيديو.":"Check the range: end must be after start and within the video duration."}</div>}</div>:<div className="chapter-selection"><div className="card-heading"><strong>{text.chapters} ({selectedChapters.length}/{preview.chapters.length})</strong><div className="selection-actions"><button type="button" onClick={()=>setSelectedChapters(preview.chapters.map(c=>c.index))}>{text.selectAll}</button><button type="button" onClick={()=>setSelectedChapters([])}>{text.deselectAll}</button></div></div><div className="chapter-list">{preview.chapters.map(ch=><label className="chapter-item" key={ch.index}><input type="checkbox" checked={selectedChapters.includes(ch.index)} onChange={e=>setSelectedChapters(e.target.checked?[...selectedChapters,ch.index]:selectedChapters.filter(n=>n!==ch.index))}/><span className="chapter-number">{String(ch.index).padStart(2,"0")}</span><span className="chapter-time">{timeValue(ch.start_seconds)}</span><span className="chapter-title">{ch.title}</span></label>)}</div><small>{lang==="ar"?"كل فصل مختار هيتحفظ في ملف منفصل باسم رقم الفصل وعنوانه.":"Each selected chapter is saved as a separate file with its chapter number and title."}</small></div>}</div>}</section>}
      {mode==="playlist"&&preview?.is_playlist&&<section className="card list-card"><div className="card-heading"><h2>{text.more}</h2><span className="count">{selectedPlaylistItems.length} / {playlistItems.length} {text.selectedCount}</span></div><div className="selection-actions"><button type="button" onClick={()=>setSelectedPlaylistItems(playlistItems.map(item=>item.index))}>{text.selectAll}</button><button type="button" onClick={()=>setSelectedPlaylistItems([])}>{text.deselectAll}</button></div><div className="playlist-list">{playlistItems.map(item=><label className="playlist-item" key={item.id}><input type="checkbox" checked={selectedPlaylistItems.includes(item.index)} onChange={e=>setSelectedPlaylistItems(e.target.checked?[...selectedPlaylistItems,item.index]:selectedPlaylistItems.filter(n=>n!==item.index))}/><span className="order">{String(item.index).padStart(2,"0")}</span><span className="item-title">{item.title}</span><span className="item-duration">{fmtDuration(item.duration)}</span></label>)}</div>{selectedPlaylistItems.length===0&&<div className="inline-error">{lang==="ar"?"اختار فيديو واحد على الأقل من القائمة.":"Select at least one playlist item to download."}</div>}</section>}<section className="card settings-card">
        <div className="settings-grid"><div className="quality-block"><label>{text.quality}</label><div className="quality-select-wrap"><select value={quality} onChange={e=>setQuality(e.target.value)} disabled={busy}><option value="">{text.chooseQuality}</option>{qualities.map(q=><option key={q.id} value={q.id}>{lang==="ar"?(q.id==="Best"?"أفضل جودة":q.id==="MP3"?"صوت MP3":q.id):q.label}</option>)}</select><span className="select-chevron">⌄</span></div><div className="estimate-heading">{mode==="playlist"?text.totalEstimate:text.size} <small>{text.approx}</small></div><div className="quality-estimates">{qualities.map(q=><div key={q.id} className={quality===q.id?"selected":""} aria-pressed={quality===q.id}><span>{lang==="ar"?(q.id==="Best"?"أفضل جودة":q.id==="MP3"?"صوت MP3":q.id):q.label}</span><b>{fmtSize(sizeMap[q.id]?.bytes)}</b></div>)}</div><p className="size-note">{text.sizeNote}</p></div>
          <div className="folder-block"><label>{text.folder}</label><div className="folder-field"><span className="folder-path" title={folder}>{folder||"Downloads"}</span><button onClick={pickFolder} disabled={busy} className="folder-btn"><FolderOpen size={16}/>{text.choose}</button></div>
          {mode==="playlist"&&<div className="playlist-options"><label className="check-row"><input type="checkbox" checked={playlistFolder} onChange={e=>setPlaylistFolder(e.target.checked)} disabled={busy}/><span>{text.listFolder}</span></label><label className="check-row"><input type="checkbox" checked={numbering} onChange={e=>setNumbering(e.target.checked)} disabled={busy}/><span>{text.numbering}</span></label></div>}
          <div className="safe-note"><ShieldCheck size={15}/>{text.legal}</div>
        </div></div>
      </section>
      <section className="download-panel"><div className="download-actions"><button className="download-btn" onClick={startDownload} disabled={busy||previewBusy||toolsBusy||toolsReady!==true||!quality}><Download size={18}/>{busy?text.busy:text.start}</button>{busy&&<button className="cancel-btn" onClick={cancel}><X size={16}/>{text.cancel}</button>}<div className="ready-note"><Sparkles size={15}/>{text.ready}</div></div>
        {(busy||progress>0)&&<div className="progress-area"><div className="progress-top"><span>{busy?(progressStage||text.busy):text.done}</span><strong>{Math.round(progress)}%</strong></div><div className="progress-track"><div className={`progress-fill ${busy&&progress===0?"indeterminate":""}`} style={{width:`${progress}%`}}/></div><div className="progress-details">{speed&&<span><Download size={13}/>{text.speed}: {speed}</span>}{eta&&<span><Clock3 size={13}/>{text.eta}: {eta}</span>}{downloadedBytes>0&&<span><Download size={13}/>{text.dataTransferred}: {fmtSize(downloadedBytes)}</span>}</div></div>}
      </section>
    </main>
    <footer className="footer"><span>ClipNest v2.0</span><span>Built for Windows <span className="footer-sep">•</span> Private by design</span></footer>
    {completed&&<div className="modal-backdrop"><div className="completion-modal"><button className="modal-close" onClick={()=>setCompleted(false)}><X size={17}/></button><div className="completion-icon"><Check size={28}/></div><h2>{text.done}</h2><p>{text.doneMsg}</p><div className="modal-actions"><button className="browse-btn" onClick={browse}><FolderOpen size={17}/>{text.browse}<ExternalLink size={14}/></button><button className="ok-btn" onClick={()=>setCompleted(false)}>{text.ok}</button></div></div></div>}
  </div>;
}