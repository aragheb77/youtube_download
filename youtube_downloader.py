from __future__ import annotations

import io
import os
import queue
import re
import shutil
import sys
import threading
import tkinter as tk
import urllib.request
from pathlib import Path
from tkinter import filedialog, messagebox, ttk

import yt_dlp
from PIL import Image, ImageTk

APP_NAME = "YouTube Downloader"
BG = "#F3F6FB"
CARD = "#FFFFFF"
INK = "#18243A"
MUTED = "#6B7890"
ACCENT = "#315FEA"
ACCENT_DARK = "#244AC0"
BORDER = "#E1E7F0"
GREEN = "#16865D"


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
        self.root.geometry("850x760")
        self.root.minsize(760, 680)
        self.root.configure(bg=BG)
        self.events: queue.Queue = queue.Queue()
        self.busy = False
        self.output_dir = str(Path.home() / "Downloads")
        self.preview_after_id = None
        self.preview_token = 0
        self.preview_photo = None
        self.downloaded_paths: set[str] = set()
        self._build_ui()
        self.root.after(100, self._poll_events)

    def _build_ui(self):
        style = ttk.Style()
        try:
            style.theme_use("clam")
        except tk.TclError:
            pass
        style.configure("TCombobox", padding=7, fieldbackground="#FFFFFF", background="#FFFFFF")
        style.configure("Horizontal.TProgressbar", troughcolor="#E8EDF6", background=ACCENT, bordercolor="#E8EDF6")
        style.configure("TScrollbar", background="#DCE3EF", troughcolor=BG, bordercolor=BG, arrowsize=12)

        page = tk.Frame(self.root, bg=BG)
        page.pack(fill="both", expand=True, padx=26, pady=22)

        header = tk.Frame(page, bg=BG)
        header.pack(fill="x", pady=(0, 18))
        brand = tk.Frame(header, bg=ACCENT, width=46, height=46)
        brand.pack(side="left")
        brand.pack_propagate(False)
        tk.Label(brand, text="▶", font=("Segoe UI", 18, "bold"), fg="white", bg=ACCENT).pack(expand=True)
        titlebox = tk.Frame(header, bg=BG)
        titlebox.pack(side="left", padx=13)
        tk.Label(titlebox, text="YouTube Downloader", font=("Segoe UI", 21, "bold"), fg=INK, bg=BG).pack(anchor="w")
        tk.Label(titlebox, text="نزّل المحتوى المصرّح لك بحفظه بسهولة", font=("Segoe UI", 10), fg=MUTED, bg=BG).pack(anchor="w", pady=(2, 0))
        tk.Label(header, text="WINDOWS DESKTOP", font=("Segoe UI", 8, "bold"), fg=MUTED, bg=BG).pack(side="right", anchor="s", pady=7)

        url_card = self._card(page)
        tk.Label(url_card, text="رابط الفيديو", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w")
        url_row = tk.Frame(url_card, bg=CARD)
        url_row.pack(fill="x", pady=(9, 0))
        self.url_var = tk.StringVar()
        self.url_entry = tk.Entry(url_row, textvariable=self.url_var, font=("Segoe UI", 11), bg="#FAFBFE",
                                  fg=INK, insertbackground=INK, relief="flat", highlightthickness=1,
                                  highlightbackground=BORDER, highlightcolor=ACCENT)
        self.url_entry.pack(side="left", fill="x", expand=True, ipady=11, padx=(0, 9))
        self.paste_btn = tk.Button(url_row, text="لصق الرابط", command=self._paste_url, font=("Segoe UI", 10, "bold"),
                                   bg="#EEF2FF", fg=ACCENT, activebackground="#E1E8FF", activeforeground=ACCENT,
                                   relief="flat", cursor="hand2", padx=14, pady=8)
        self.paste_btn.pack(side="left")
        self.url_entry.bind("<Control-v>", self._paste_key)
        self.url_entry.bind("<Control-V>", self._paste_key)
        self.url_entry.bind("<Shift-Insert>", self._paste_key)
        self.url_var.trace_add("write", self._url_changed)
        tk.Label(url_card, text="الصق الرابط أو اكتبه — ستظهر معاينة الفيديو تلقائيًا", font=("Segoe UI", 9), fg=MUTED, bg=CARD).pack(anchor="w", pady=(8, 0))

        preview_card = self._card(page)
        tk.Label(preview_card, text="معاينة الفيديو", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w", pady=(0, 10))
        preview_row = tk.Frame(preview_card, bg=CARD)
        preview_row.pack(fill="x")
        self.thumb_label = tk.Label(preview_row, text="▶", font=("Segoe UI", 26), fg="#9AA7BC", bg="#EDF1F7",
                                   width=19, height=6, relief="flat")
        self.thumb_label.pack(side="left", padx=(0, 14))
        info = tk.Frame(preview_row, bg=CARD)
        info.pack(side="left", fill="both", expand=True)
        self.preview_title = tk.Label(info, text="أضف رابط فيديو لعرض المعاينة", font=("Segoe UI", 12, "bold"),
                                      fg=INK, bg=CARD, justify="left", anchor="w", wraplength=500)
        self.preview_title.pack(fill="x", anchor="w", pady=(4, 8))
        self.preview_channel = tk.Label(info, text="اسم القناة سيظهر هنا", font=("Segoe UI", 10), fg=MUTED, bg=CARD, anchor="w")
        self.preview_channel.pack(fill="x", anchor="w")
        self.preview_duration = tk.Label(info, text="المدة: —", font=("Segoe UI", 9), fg=MUTED, bg=CARD, anchor="w")
        self.preview_duration.pack(fill="x", anchor="w", pady=(5, 0))
        self.preview_status = tk.Label(info, text="بانتظار رابط الفيديو", font=("Segoe UI", 9), fg=ACCENT, bg=CARD, anchor="w")
        self.preview_status.pack(fill="x", anchor="w", pady=(9, 0))

        settings = self._card(page)
        tk.Label(settings, text="إعدادات التنزيل", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w")
        settings_row = tk.Frame(settings, bg=CARD)
        settings_row.pack(fill="x", pady=(12, 0))
        quality_box = tk.Frame(settings_row, bg=CARD)
        quality_box.pack(side="left", padx=(0, 18))
        tk.Label(quality_box, text="الجودة", font=("Segoe UI", 9, "bold"), fg=MUTED, bg=CARD).pack(anchor="w", pady=(0, 5))
        self.quality_var = tk.StringVar(value="أفضل جودة")
        self.quality = ttk.Combobox(quality_box, textvariable=self.quality_var, state="readonly", width=19,
            values=["أفضل جودة", "1080p", "720p", "480p", "360p", "الصوت فقط (MP3)"])
        self.quality.pack(anchor="w")

        folder_box = tk.Frame(settings_row, bg=CARD)
        folder_box.pack(side="left", fill="x", expand=True)
        tk.Label(folder_box, text="مجلد الحفظ", font=("Segoe UI", 9, "bold"), fg=MUTED, bg=CARD).pack(anchor="w", pady=(0, 5))
        folder_row = tk.Frame(folder_box, bg=CARD)
        folder_row.pack(fill="x")
        self.folder_var = tk.StringVar(value=self.output_dir)
        self.folder_entry = tk.Entry(folder_row, textvariable=self.folder_var, font=("Segoe UI", 10), bg="#FAFBFE",
                                     fg=INK, relief="flat", highlightthickness=1, highlightbackground=BORDER)
        self.folder_entry.pack(side="left", fill="x", expand=True, ipady=8, padx=(0, 8))
        tk.Button(folder_row, text="استعراض", command=self._choose_folder, font=("Segoe UI", 9, "bold"),
                  bg="#F1F4F9", fg=INK, activebackground="#E6EBF4", relief="flat", cursor="hand2", padx=12, pady=7).pack(side="left")

        action_row = tk.Frame(page, bg=BG)
        action_row.pack(fill="x", pady=(2, 14))
        self.download_btn = tk.Button(action_row, text="▶   بدء التنزيل", command=self._start_download,
            font=("Segoe UI", 11, "bold"), bg=ACCENT, fg="white", activebackground=ACCENT_DARK,
            activeforeground="white", relief="flat", cursor="hand2", padx=24, pady=11)
        self.download_btn.pack(side="left")
        tk.Button(action_row, text="فتح مجلد التنزيل", command=self._open_folder, font=("Segoe UI", 10, "bold"),
                  bg="#E8EDF5", fg=INK, activebackground="#DDE4EF", relief="flat", cursor="hand2", padx=15, pady=11).pack(side="left", padx=9)
        tk.Label(action_row, text="مجاني • بدون اشتراك", font=("Segoe UI", 9, "bold"), fg=GREEN, bg=BG).pack(side="right", anchor="center")

        progress_card = self._card(page)
        status_row = tk.Frame(progress_card, bg=CARD)
        status_row.pack(fill="x")
        tk.Label(status_row, text="حالة التنزيل", font=("Segoe UI", 10, "bold"), fg=INK, bg=CARD).pack(side="left")
        self.progress_percent = tk.Label(status_row, text="0%", font=("Segoe UI", 10, "bold"), fg=ACCENT, bg=CARD)
        self.progress_percent.pack(side="right")
        self.progress = ttk.Progressbar(progress_card, mode="determinate", maximum=100)
        self.progress.pack(fill="x", pady=(10, 7))
        self.status_var = tk.StringVar(value="جاهز لتنزيل الفيديو")
        tk.Label(progress_card, textvariable=self.status_var, font=("Segoe UI", 9), fg=MUTED, bg=CARD, anchor="w").pack(fill="x")

        log_card = self._card(page)
        log_header = tk.Frame(log_card, bg=CARD)
        log_header.pack(fill="x")
        tk.Label(log_header, text="سجل العملية", font=("Segoe UI", 10, "bold"), fg=INK, bg=CARD).pack(side="left")
        tk.Button(log_header, text="مسح", command=self._clear_log, font=("Segoe UI", 9), bg=CARD, fg=MUTED,
                  activebackground=CARD, relief="flat", cursor="hand2").pack(side="right")
        log_frame = tk.Frame(log_card, bg=CARD)
        log_frame.pack(fill="both", expand=True, pady=(8, 0))
        self.log = tk.Text(log_frame, height=4, wrap="word", font=("Consolas", 9), bg="#F8FAFD",
                           fg="#53627A", relief="flat", borderwidth=0, state="disabled")
        scrollbar = ttk.Scrollbar(log_frame, command=self.log.yview)
        self.log.configure(yscrollcommand=scrollbar.set)
        self.log.pack(side="left", fill="both", expand=True)
        scrollbar.pack(side="right", fill="y")

        tk.Label(page, text="استخدم التطبيق فقط لتنزيل المحتوى الذي تملكه أو لديك إذن بحفظه.",
                 font=("Segoe UI", 8), fg=MUTED, bg=BG).pack(anchor="center", pady=(10, 0))

    def _card(self, parent):
        card = tk.Frame(parent, bg=CARD, highlightthickness=1, highlightbackground=BORDER)
        card.pack(fill="x", pady=(0, 12))
        inner = tk.Frame(card, bg=CARD)
        inner.pack(fill="both", expand=True, padx=16, pady=14)
        # Return inner content frame while retaining card styling.
        return inner

    def _paste_key(self, _event=None):
        self._paste_url()
        return "break"

    def _paste_url(self):
        try:
            value = self.root.clipboard_get()
        except tk.TclError:
            self.status_var.set("لا يوجد نص في الحافظة")
            return
        self.url_var.set(value.strip())
        self.url_entry.focus_set()
        self.url_entry.icursor("end")

    def _url_changed(self, *_):
        if self.preview_after_id:
            try:
                self.root.after_cancel(self.preview_after_id)
            except tk.TclError:
                pass
        value = self.url_var.get().strip()
        self.preview_token += 1
        token = self.preview_token
        if not value:
            self.preview_title.configure(text="أضف رابط فيديو لعرض المعاينة")
            self.preview_channel.configure(text="اسم القناة سيظهر هنا")
            self.preview_duration.configure(text="المدة: —")
            self.preview_status.configure(text="بانتظار رابط الفيديو", fg=ACCENT)
            self.thumb_label.configure(image="", text="▶")
            self.preview_photo = None
            return
        if not value.startswith(("https://", "http://")):
            self.preview_title.configure(text="الرابط لا يبدو صالحًا")
            self.preview_status.configure(text="تأكد من نسخ رابط YouTube كاملًا", fg="#C24141")
            return
        self.preview_title.configure(text="جارٍ جلب بيانات الفيديو...")
        self.preview_channel.configure(text="يتم التحقق من الرابط")
        self.preview_duration.configure(text="المدة: —")
        self.preview_status.configure(text="جاري تحميل المعاينة", fg=ACCENT)
        self.preview_after_id = self.root.after(650, lambda: self._fetch_preview(value, token))

    def _fetch_preview(self, url, token):
        threading.Thread(target=self._preview_worker, args=(url, token), daemon=True).start()

    def _preview_worker(self, url, token):
        try:
            options = {"quiet": True, "no_warnings": True, "skip_download": True, "noplaylist": True}
            with yt_dlp.YoutubeDL(options) as ydl:
                info = ydl.extract_info(url, download=False)
            title = info.get("title") or "عنوان غير متاح"
            channel = info.get("channel") or info.get("uploader") or "القناة غير متاحة"
            duration = info.get("duration")
            duration_text = self._format_duration(duration)
            thumb = None
            thumb_url = info.get("thumbnail")
            if thumb_url:
                request = urllib.request.Request(thumb_url, headers={"User-Agent": "Mozilla/5.0"})
                with urllib.request.urlopen(request, timeout=12) as response:
                    thumb = response.read(2_000_000)
            self.events.put(("preview", token, url, title, channel, duration_text, thumb, None))
        except Exception as exc:
            self.events.put(("preview", token, url, "", "", "—", None, str(exc)))

    @staticmethod
    def _format_duration(seconds):
        if seconds is None:
            return "—"
        seconds = int(seconds)
        hours, remainder = divmod(seconds, 3600)
        minutes, seconds = divmod(remainder, 60)
        return f"{hours:d}:{minutes:02d}:{seconds:02d}" if hours else f"{minutes:02d}:{seconds:02d}"

    def _show_preview(self, event):
        _, token, url, title, channel, duration, thumb, error = event
        if token != self.preview_token or url != self.url_var.get().strip():
            return
        if error:
            self.preview_title.configure(text="تعذر جلب معاينة الفيديو")
            self.preview_channel.configure(text="قد يكون الرابط خاصًا أو غير مدعوم")
            self.preview_duration.configure(text="المدة: —")
            self.preview_status.configure(text="راجع الرابط وحاول مرة أخرى", fg="#C24141")
            self._log(f"تعذر عرض المعاينة: {error}")
            return
        self.preview_title.configure(text=title)
        self.preview_channel.configure(text=channel)
        self.preview_duration.configure(text=f"المدة: {duration}")
        self.preview_status.configure(text="تم التحقق من الرابط ✓", fg=GREEN)
        if thumb:
            try:
                image = Image.open(io.BytesIO(thumb)).convert("RGB")
                image.thumbnail((190, 112), Image.Resampling.LANCZOS)
                self.preview_photo = ImageTk.PhotoImage(image)
                self.thumb_label.configure(image=self.preview_photo, text="", width=190, height=112)
            except Exception:
                self.thumb_label.configure(image="", text="▶")
        else:
            self.thumb_label.configure(image="", text="▶")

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
        if data.get("status") == "downloading":
            total = data.get("total_bytes") or data.get("total_bytes_estimate")
            downloaded = data.get("downloaded_bytes", 0)
            percent = min(100, downloaded / total * 100) if total else 0
            speed, eta = data.get("speed"), data.get("eta")
            speed_text = f"{speed / 1024 / 1024:.2f} MB/s" if speed else "—"
            eta_text = self._format_duration(eta) if eta is not None else "—"
            filename = data.get("filename")
            if filename:
                self.downloaded_paths.add(str(filename))
            self.events.put(("progress", percent, f"جارٍ التنزيل: {percent:.1f}% | {speed_text} | المتبقي {eta_text}"))
        elif data.get("status") == "finished":
            filename = data.get("filename")
            if filename:
                self.downloaded_paths.add(str(filename))
            self.events.put(("progress", 100, "اكتمل النقل، جارٍ دمج الصوت والفيديو..."))

    def _start_download(self):
        if self.busy:
            return
        url = self.url_var.get().strip()
        if not url.startswith(("https://", "http://")):
            messagebox.showwarning(APP_NAME, "أدخل رابط فيديو صحيحًا.")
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
            max_height = {"1080p": 1080, "720p": 720, "480p": 480, "360p": 360}.get(quality)
            height = f"[height<={max_height}]" if max_height else ""
            # Prefer a ready-to-play MP4; if unavailable, merge separate streams.
            fmt = f"best[ext=mp4]{height}/best{height}/bestvideo[ext=mp4]{height}+bestaudio[ext=m4a]/bestvideo{height}+bestaudio/best"
            postprocessors = []

        bundled_ffmpeg_dir = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent)) / "ffmpeg"
        ffmpeg_location = str(bundled_ffmpeg_dir) if (bundled_ffmpeg_dir / "ffmpeg.exe").exists() else shutil.which("ffmpeg")
        self.downloaded_paths.clear()
        options = {
            "format": fmt,
            "outtmpl": str(folder / "%(title).160B [%(id)s].%(ext)s"),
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
            "keepvideo": False,
            "overwrites": True,
        }
        if ffmpeg_location:
            options["ffmpeg_location"] = ffmpeg_location
        self.busy = True
        self.download_btn.configure(state="disabled", text="جارٍ التنزيل...")
        self.progress.configure(value=0)
        self.progress_percent.configure(text="0%")
        self.status_var.set("جارٍ بدء التنزيل...")
        self._log(f"بدء التنزيل: {url}")
        threading.Thread(target=self._download_worker, args=(url, options, folder, quality), daemon=True).start()

    def _download_worker(self, url, options, folder, quality):
        try:
            with yt_dlp.YoutubeDL(options) as downloader:
                result = downloader.download([url])
            if result == 0 and quality != "الصوت فقط (MP3)":
                self._cleanup_format_fragments()
            self.events.put(("done", result == 0, "اكتمل التنزيل بنجاح." if result == 0 else "انتهت العملية مع وجود مشكلة."))
        except Exception as exc:
            self.events.put(("done", False, str(exc)))

    def _cleanup_format_fragments(self):
        # Remove only yt-dlp format-specific intermediate files when the merged target exists.
        for raw_path in tuple(self.downloaded_paths):
            path = Path(raw_path)
            match = re.search(r"\.f\d+(?=\.[^.]+$)", path.name)
            if not match or not path.exists():
                continue
            final_name = path.name[:match.start()] + path.name[match.end():]
            final_path = path.with_name(final_name)
            if final_path.exists() and final_path.stat().st_size > 0:
                try:
                    path.unlink()
                    self.events.put(("log", f"تم تنظيف ملف مؤقت: {path.name}"))
                except OSError as exc:
                    self.events.put(("log", f"تعذر حذف الملف المؤقت {path.name}: {exc}"))

    def _poll_events(self):
        try:
            while True:
                event = self.events.get_nowait()
                kind = event[0]
                if kind == "log":
                    self._log(event[1])
                elif kind == "preview":
                    self._show_preview(event)
                elif kind == "progress":
                    self.progress.configure(value=event[1])
                    self.progress_percent.configure(text=f"{int(event[1])}%")
                    self.status_var.set(event[2])
                elif kind == "done":
                    self.busy = False
                    self.download_btn.configure(state="normal", text="▶   بدء التنزيل")
                    self.status_var.set(event[2])
                    self._log(event[2])
                    if event[1]:
                        self.progress.configure(value=100)
                        self.progress_percent.configure(text="100%")
                        self.root.bell()
                    else:
                        messagebox.showerror(APP_NAME, f"تعذر إكمال التنزيل:\n{event[2]}\n\nراجع سجل العملية.")
        except queue.Empty:
            pass
        self.root.after(100, self._poll_events)


def main():
    root = tk.Tk()
    DownloaderApp(root)
    root.mainloop()


if __name__ == "__main__":
    main()
