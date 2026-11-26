from __future__ import annotations

import os
import sys
import shutil
import queue
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk
from pathlib import Path

import yt_dlp

APP_NAME = "YouTube Downloader"


class QueueLogger:
    def __init__(self, events: queue.Queue):
        self.events = events

    def debug(self, message):
        pass

    def warning(self, message):
        self.events.put(("log", f"تحذير: {message}"))

    def error(self, message):
        self.events.put(("log", f"خطأ: {message}"))


class DownloaderApp:
    def __init__(self, root: tk.Tk):
        self.root = root
        self.root.title(APP_NAME)
        self.root.geometry("720x500")
        self.root.minsize(620, 450)
        self.root.configure(bg="#f4f6fb")
        self.events: queue.Queue = queue.Queue()
        self.busy = False
        self.output_dir = str(Path.home() / "Downloads")
        self._build_ui()
        self.root.after(120, self._poll_events)

    def _build_ui(self):
        style = ttk.Style()
        try:
            style.theme_use("clam")
        except tk.TclError:
            pass
        style.configure("TButton", font=("Segoe UI", 10), padding=8)
        style.configure("TLabel", background="#f4f6fb", font=("Segoe UI", 10))
        style.configure("Title.TLabel", font=("Segoe UI", 20, "bold"), foreground="#172554")
        style.configure("Hint.TLabel", foreground="#64748b", font=("Segoe UI", 9))
        style.configure("TLabelframe", background="#f4f6fb")
        style.configure("TLabelframe.Label", background="#f4f6fb", font=("Segoe UI", 10, "bold"))

        outer = ttk.Frame(self.root, padding=24)
        outer.pack(fill="both", expand=True)
        ttk.Label(outer, text="YouTube Downloader", style="Title.TLabel").pack(anchor="w")
        ttk.Label(outer, text="واجهة بسيطة لتنزيل المحتوى المصرّح لك بحفظه", style="Hint.TLabel").pack(anchor="w", pady=(4, 22))
        ttk.Label(outer, text="رابط الفيديو").pack(anchor="w")
        self.url_var = tk.StringVar()
        self.url_entry = ttk.Entry(outer, textvariable=self.url_var, font=("Segoe UI", 11))
        self.url_entry.pack(fill="x", pady=(6, 16))
        self.url_entry.focus_set()

        options = ttk.LabelFrame(outer, text="إعدادات التنزيل", padding=12)
        options.pack(fill="x")
        row = ttk.Frame(options)
        row.pack(fill="x")
        ttk.Label(row, text="الجودة").pack(side="left")
        self.quality_var = tk.StringVar(value="أفضل جودة")
        self.quality = ttk.Combobox(row, textvariable=self.quality_var, state="readonly", width=18,
            values=["أفضل جودة", "1080p", "720p", "480p", "360p", "الصوت فقط (MP3)"])
        self.quality.pack(side="left", padx=(8, 24))
        ttk.Label(row, text="المجلد").pack(side="left")
        self.folder_var = tk.StringVar(value=self.output_dir)
        ttk.Entry(row, textvariable=self.folder_var).pack(side="left", fill="x", expand=True, padx=8)
        ttk.Button(row, text="اختيار", command=self._choose_folder).pack(side="left")

        actions = ttk.Frame(outer)
        actions.pack(fill="x", pady=18)
        self.download_btn = ttk.Button(actions, text="بدء التنزيل", command=self._start_download)
        self.download_btn.pack(side="left")
        ttk.Button(actions, text="فتح مجلد التنزيل", command=self._open_folder).pack(side="left", padx=8)
        ttk.Button(actions, text="مسح السجل", command=self._clear_log).pack(side="right")
        self.progress = ttk.Progressbar(outer, mode="determinate", maximum=100)
        self.progress.pack(fill="x", pady=(0, 10))
        self.status_var = tk.StringVar(value="جاهز")
        ttk.Label(outer, textvariable=self.status_var, style="Hint.TLabel").pack(anchor="w")
        ttk.Label(outer, text="سجل العملية").pack(anchor="w", pady=(14, 4))
        log_frame = ttk.Frame(outer)
        log_frame.pack(fill="both", expand=True)
        self.log = tk.Text(log_frame, height=9, wrap="word", font=("Consolas", 9),
                           bg="#ffffff", fg="#1e293b", relief="solid", borderwidth=1, state="disabled")
        scrollbar = ttk.Scrollbar(log_frame, command=self.log.yview)
        self.log.configure(yscrollcommand=scrollbar.set)
        self.log.pack(side="left", fill="both", expand=True)
        scrollbar.pack(side="right", fill="y")
        ttk.Label(outer,
            text="ملاحظة: استخدم البرنامج فقط للمحتوى الذي تملكه أو لديك إذن بتنزيله، والتزم بشروط المنصة وحقوق النشر.",
            style="Hint.TLabel", wraplength=650).pack(anchor="w", pady=(12, 0))

    def _log(self, text: str):
        self.log.configure(state="normal")
        self.log.insert("end", text + "\n")
        self.log.see("end")
        self.log.configure(state="disabled")

    def _clear_log(self):
        self.log.configure(state="normal")
        self.log.delete("1.0", "end")
        self.log.configure(state="disabled")

    def _choose_folder(self):
        folder = filedialog.askdirectory(initialdir=self.folder_var.get() or self.output_dir)
        if folder:
            self.folder_var.set(folder)

    def _open_folder(self):
        folder = Path(self.folder_var.get()).expanduser()
        folder.mkdir(parents=True, exist_ok=True)
        try:
            os.startfile(str(folder))
        except AttributeError:
            messagebox.showinfo(APP_NAME, str(folder))

    def _progress_hook(self, data):
        status = data.get("status")
        if status == "downloading":
            total = data.get("total_bytes") or data.get("total_bytes_estimate")
            downloaded = data.get("downloaded_bytes", 0)
            percent = (downloaded / total * 100) if total else 0
            speed, eta = data.get("speed"), data.get("eta")
            self.events.put(("progress", percent,
                f"جارٍ التنزيل: {percent:.1f}% | السرعة: {self._fmt_speed(speed)} | المتبقي: {self._fmt_eta(eta)}"))
        elif status == "finished":
            self.events.put(("progress", 100, "اكتمل تنزيل الملف، جارٍ تجهيز الناتج..."))

    @staticmethod
    def _fmt_speed(value):
        return f"{value / 1024 / 1024:.2f} MB/s" if value else "—"

    @staticmethod
    def _fmt_eta(value):
        if value is None:
            return "—"
        mins, secs = divmod(int(value), 60)
        return f"{mins:02d}:{secs:02d}"

    def _start_download(self):
        if self.busy:
            return
        url = self.url_var.get().strip()
        if not url.startswith(("https://", "http://")):
            messagebox.showwarning(APP_NAME, "أدخل رابط فيديو صحيحًا يبدأ بـ https:// أو http://")
            return
        folder = Path(self.folder_var.get()).expanduser()
        try:
            folder.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            messagebox.showerror(APP_NAME, f"تعذر إنشاء مجلد التنزيل:\n{exc}")
            return

        quality = self.quality_var.get()
        if quality == "الصوت فقط (MP3)":
            fmt = "bestaudio/best"
            postprocessors = [{"key": "FFmpegExtractAudio", "preferredcodec": "mp3", "preferredquality": "192"}]
        else:
            heights = {"1080p": 1080, "720p": 720, "480p": 480, "360p": 360}
            height = heights.get(quality)
            fmt = f"bestvideo[height<={height}]+bestaudio/best[height<={height}]" if height else "bestvideo+bestaudio/best"
            postprocessors = []

        # PyInstaller --onefile extracts bundled FFmpeg tools into this directory.
        # In source mode, use FFmpeg from PATH if it is installed.
        bundled_ffmpeg_dir = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent)) / "ffmpeg"
        ffmpeg_exe = bundled_ffmpeg_dir / "ffmpeg.exe"
        ffmpeg_location = str(bundled_ffmpeg_dir) if ffmpeg_exe.exists() else shutil.which("ffmpeg")

        options = {
            "format": fmt,
            "outtmpl": str(folder / "%(title).180B [%(id)s].%(ext)s"),
            "noplaylist": True,
            "progress_hooks": [self._progress_hook],
            "logger": QueueLogger(self.events),
            "quiet": True,
            "no_warnings": False,
            "windowsfilenames": True,
            "merge_output_format": "mp4",
            "postprocessors": postprocessors,
            "continuedl": True,
            "retries": 3,
            "fragment_retries": 3,
        }
        if ffmpeg_location:
            options["ffmpeg_location"] = ffmpeg_location
        self.busy = True
        self.download_btn.configure(state="disabled")
        self.progress.configure(value=0)
        self.status_var.set("جارٍ بدء التنزيل...")
        self._log(f"بدء العملية: {url}")
        threading.Thread(target=self._download_worker, args=(url, options), daemon=True).start()

    def _download_worker(self, url, options):
        try:
            with yt_dlp.YoutubeDL(options) as downloader:
                result = downloader.download([url])
            self.events.put(("done", result == 0, "انتهت العملية بنجاح." if result == 0 else "انتهت العملية مع وجود مشكلة."))
        except Exception as exc:
            self.events.put(("done", False, str(exc)))

    def _poll_events(self):
        try:
            while True:
                event = self.events.get_nowait()
                kind = event[0]
                if kind == "log":
                    self._log(event[1])
                elif kind == "progress":
                    self.progress.configure(value=event[1])
                    self.status_var.set(event[2])
                elif kind == "done":
                    self.busy = False
                    self.download_btn.configure(state="normal")
                    self.status_var.set(event[2])
                    self._log(event[2])
                    if event[1]:
                        self.progress.configure(value=100)
                        self.root.bell()
                    else:
                        messagebox.showerror(APP_NAME, f"تعذر إكمال التنزيل:\n{event[2]}\n\nراجع سجل العملية أو حدّث إصدار البرنامج.")
        except queue.Empty:
            pass
        self.root.after(120, self._poll_events)


def main():
    root = tk.Tk()
    DownloaderApp(root)
    root.mainloop()


if __name__ == "__main__":
    main()
