from __future__ import annotations

import io
import os
import queue
import re
import shutil
import sys
import threading
import time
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
        screen_w = self.root.winfo_screenwidth()
        screen_h = self.root.winfo_screenheight()
        self.root.geometry(f"{max(900, screen_w - 24)}x{max(700, screen_h - 70)}+0+0")
        self.root.minsize(820, 640)
        try:
            self.root.state("zoomed")
        except tk.TclError:
            pass
        self.root.configure(bg=BG)
        self.events: queue.Queue = queue.Queue()
        self.busy = False
        self.cancel_event = threading.Event()
        self._changing_controls = False
        self._download_url = ""
        self._busy_url_change_approved = False
        self._busy_url_change_denied = False
        self._busy_folder_change_approved = False
        self._busy_folder_change_denied = False
        self._last_url = ""
        self._last_folder = str(Path.home() / "Downloads")
        self._last_quality = "أفضل جودة"
        self._last_playlist = False
        self._last_numbering = False
        self.preview_info = None
        self.quality_sizes = {}
        self.playlist_var = tk.BooleanVar(value=False)
        self.quality_display_map = {}
        self.current_playlist_info = None
        self.playlist_folder_var = None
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
        style.configure("TNotebook", background=BG, borderwidth=0)
        style.configure("TNotebook.Tab", padding=(22, 11), font=("Segoe UI", 10, "bold"))
        style.map("TNotebook.Tab", background=[("selected", CARD)], foreground=[("selected", ACCENT)])
        style.configure("Treeview", background=CARD, fieldbackground=CARD, foreground=INK,
                        rowheight=32, font=("Segoe UI", 9), borderwidth=0)
        style.configure("Treeview.Heading", background="#EEF2F8", foreground=INK,
                        font=("Segoe UI", 9, "bold"), padding=8, relief="flat")
        style.map("Treeview", background=[("selected", "#E7EDFF")], foreground=[("selected", INK)])
        style.configure("TCombobox", padding=8, fieldbackground=CARD, background=CARD)
        style.configure("Horizontal.TProgressbar", troughcolor="#E8EDF6", background=ACCENT, bordercolor="#E8EDF6")
        style.configure("TScrollbar", background="#DCE3EF", troughcolor=BG, bordercolor=BG, arrowsize=12)

        outer = tk.Frame(self.root, bg=BG)
        outer.pack(fill="both", expand=True)
        canvas = tk.Canvas(outer, bg=BG, highlightthickness=0)
        vscroll = ttk.Scrollbar(outer, orient="vertical", command=canvas.yview)
        canvas.configure(yscrollcommand=vscroll.set)
        vscroll.pack(side="right", fill="y")
        canvas.pack(side="left", fill="both", expand=True)
        page = tk.Frame(canvas, bg=BG)
        page_id = canvas.create_window((0, 0), window=page, anchor="nw")
        page.bind("<Configure>", lambda _e: canvas.configure(scrollregion=canvas.bbox("all")))
        canvas.bind("<Configure>", lambda e: canvas.itemconfigure(page_id, width=e.width))
        canvas.bind_all("<MouseWheel>", lambda e: canvas.yview_scroll(int(-e.delta / 120), "units"))

        header = tk.Frame(page, bg=BG)
        header.pack(fill="x", padx=26, pady=(20, 14))
        brand = tk.Frame(header, bg=ACCENT, width=48, height=48)
        brand.pack(side="left"); brand.pack_propagate(False)
        tk.Label(brand, text="▶", font=("Segoe UI", 19, "bold"), fg="white", bg=ACCENT).pack(expand=True)
        titlebox = tk.Frame(header, bg=BG); titlebox.pack(side="left", padx=14)
        tk.Label(titlebox, text="YouTube Downloader", font=("Segoe UI", 22, "bold"), fg=INK, bg=BG).pack(anchor="w")
        tk.Label(titlebox, text="واجهة بسيطة لتنزيل الفيديوهات وقوائم التشغيل", font=("Segoe UI", 10), fg=MUTED, bg=BG).pack(anchor="w", pady=(3, 0))
        tk.Label(header, text="WINDOWS DESKTOP", font=("Segoe UI", 8, "bold"), fg=MUTED, bg=BG).pack(side="right", anchor="s", pady=8)

        content = tk.Frame(page, bg=BG); content.pack(fill="both", expand=True, padx=26)
        url_card = self._card(content)
        tk.Label(url_card, text="رابط YouTube", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w")
        url_row = tk.Frame(url_card, bg=CARD); url_row.pack(fill="x", pady=(9, 0))
        self.url_var = tk.StringVar()
        self.url_entry = tk.Entry(url_row, textvariable=self.url_var, font=("Segoe UI", 11), bg="#F8FAFD",
            fg=INK, insertbackground=INK, relief="flat", highlightthickness=1, highlightbackground=BORDER, highlightcolor=ACCENT)
        self.url_entry.pack(side="left", fill="x", expand=True, ipady=12, padx=(0, 10))
        self.paste_btn = tk.Button(url_row, text="لصق الرابط", command=self._paste_url, font=("Segoe UI", 10, "bold"),
            bg="#EEF2FF", fg=ACCENT, activebackground="#E1E8FF", activeforeground=ACCENT,
            relief="flat", cursor="hand2", padx=18, pady=9)
        self.paste_btn.pack(side="left")
        self.url_entry.bind("<Control-v>", self._paste_key); self.url_entry.bind("<Control-V>", self._paste_key)
        self.url_entry.bind("<Shift-Insert>", self._paste_key); self.url_entry.bind("<FocusOut>", self._url_focus_out, add="+")
        self.url_var.trace_add("write", self._url_changed)
        tk.Label(url_card, text="الصق الرابط أو اكتبه — المعاينة وتقديرات الحجم هتتحدث تلقائيًا",
                 font=("Segoe UI", 9), fg=MUTED, bg=CARD).pack(anchor="w", pady=(7, 0))

        preview_card = self._card(content)
        tk.Label(preview_card, text="معاينة المحتوى", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w", pady=(0, 11))
        preview_row = tk.Frame(preview_card, bg=CARD); preview_row.pack(fill="x")
        self.thumb_label = tk.Label(preview_row, text="▶", font=("Segoe UI", 26), fg="#9AA7BC",
            bg="#EDF1F7", width=24, height=7, relief="flat")
        self.thumb_label.pack(side="left", padx=(0, 16))
        info = tk.Frame(preview_row, bg=CARD); info.pack(side="left", fill="both", expand=True)
        self.preview_title = tk.Label(info, text="أدخل رابطًا لعرض الفيديو", font=("Segoe UI", 13, "bold"),
            fg=INK, bg=CARD, justify="left", anchor="w", wraplength=700)
        self.preview_title.pack(fill="x", anchor="w", pady=(5, 8))
        self.preview_channel = tk.Label(info, text="اسم القناة", font=("Segoe UI", 10), fg=MUTED, bg=CARD, anchor="w")
        self.preview_channel.pack(fill="x", anchor="w")
        self.preview_duration = tk.Label(info, text="المدة: —", font=("Segoe UI", 9), fg=MUTED, bg=CARD, anchor="w")
        self.preview_duration.pack(fill="x", anchor="w", pady=(5, 0))
        self.preview_status = tk.Label(info, text="بانتظار الرابط", font=("Segoe UI", 9, "bold"), fg=ACCENT, bg=CARD, anchor="w")
        self.preview_status.pack(fill="x", anchor="w", pady=(10, 0))

        mode_card = self._card(content)
        tk.Label(mode_card, text="نوع التنزيل", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(anchor="w", pady=(0, 10))
        self.mode_tabs = ttk.Notebook(mode_card)
        self.mode_tabs.pack(fill="x", expand=True)
        self.single_tab = tk.Frame(self.mode_tabs, bg=CARD)
        self.playlist_tab = tk.Frame(self.mode_tabs, bg=CARD)
        self.mode_tabs.add(self.single_tab, text="  فيديو منفرد  ")
        self.mode_tabs.add(self.playlist_tab, text="  Playlist  ")
        tk.Label(self.single_tab, text="تنزيل فيديو واحد من الرابط الحالي.", font=("Segoe UI", 10),
                 fg=MUTED, bg=CARD).pack(anchor="w", padx=14, pady=14)

        tk.Label(self.playlist_tab, text="معاينة أول فيديو — والفيديوهات التالية في القائمة بالأسفل",
                 font=("Segoe UI", 9, "bold"), fg=MUTED, bg=CARD).pack(anchor="w", padx=12, pady=(12, 6))
        list_frame = tk.Frame(self.playlist_tab, bg=CARD); list_frame.pack(fill="both", expand=True, padx=12, pady=(0, 10))
        cols = ("title", "duration", "best", "1080", "720", "480", "360", "mp3")
        self.playlist_tree = ttk.Treeview(list_frame, columns=cols, show="headings", height=7)
        headings = {"title":"الفيديوهات التالية","duration":"المدة","best":"أفضل جودة","1080":"1080p","720":"720p","480":"480p","360":"360p","mp3":"MP3"}
        widths = {"title":440,"duration":80,"best":100,"1080":90,"720":90,"480":90,"360":90,"mp3":90}
        for col in cols:
            self.playlist_tree.heading(col, text=headings[col])
            self.playlist_tree.column(col, width=widths[col], minwidth=60, anchor="w" if col=="title" else "center",
                                      stretch=(col=="title"))
        tree_scroll = ttk.Scrollbar(list_frame, orient="vertical", command=self.playlist_tree.yview)
        hscroll = ttk.Scrollbar(list_frame, orient="horizontal", command=self.playlist_tree.xview)
        self.playlist_tree.configure(yscrollcommand=tree_scroll.set, xscrollcommand=hscroll.set)
        list_frame.grid_rowconfigure(0, weight=1)
        list_frame.grid_columnconfigure(0, weight=1)
        self.playlist_tree.grid(row=0, column=0, sticky="nsew")
        tree_scroll.grid(row=0, column=1, sticky="ns")
        hscroll.grid(row=1, column=0, sticky="ew")
        self.playlist_total_var = tk.StringVar(value="إجمالي القائمة: —")
        tk.Label(self.playlist_tab, textvariable=self.playlist_total_var, font=("Segoe UI", 9, "bold"),
                 fg=ACCENT, bg=CARD, anchor="w").pack(fill="x", padx=12, pady=(0, 12))
        self.mode_tabs.bind("<<NotebookTabChanged>>", self._mode_changed)

        settings = self._card(content)
        settings_top = tk.Frame(settings, bg=CARD); settings_top.pack(fill="x")
        tk.Label(settings_top, text="الجودة والحفظ", font=("Segoe UI", 11, "bold"), fg=INK, bg=CARD).pack(side="left")
        self.quality_var = tk.StringVar(value="أفضل جودة")
        self.quality = ttk.Combobox(settings, textvariable=self.quality_var, state="readonly", width=45)
        self.quality.pack(anchor="w", fill="x", pady=(10, 12))
        self.quality.bind("<<ComboboxSelected>>", self._quality_changed)
        self.quality_size_label = tk.Label(settings, text="الحجم المتوقع: —", font=("Segoe UI", 9, "bold"),
                                           fg=ACCENT, bg=CARD, anchor="w")
        self.quality_size_label.pack(fill="x")
        self.size_summary = tk.Label(settings, text="الحجم التقريبي لكل جودة هيظهر بعد تحليل الرابط.",
                                     font=("Segoe UI", 9), fg=MUTED, bg=CARD, anchor="w", justify="left")
        self.size_summary.pack(fill="x", pady=(6, 0))

        self.playlist_options = tk.Frame(settings, bg="#F7F9FD", highlightthickness=1, highlightbackground=BORDER)
        self.playlist_options.pack(fill="x", pady=(13, 0))
        self.playlist_folder_var = tk.BooleanVar(value=True)
        self.numbering_var = tk.BooleanVar(value=True)
        tk.Label(self.playlist_options, text="خيارات Playlist فقط", font=("Segoe UI", 9, "bold"), fg=INK, bg="#F7F9FD").pack(anchor="w", padx=12, pady=(9, 4))
        opts = tk.Frame(self.playlist_options, bg="#F7F9FD"); opts.pack(fill="x", padx=10, pady=(0, 9))
        tk.Checkbutton(opts, text="إنشاء مجلد باسم القائمة", variable=self.playlist_folder_var,
            bg="#F7F9FD", fg=INK, activebackground="#F7F9FD", selectcolor="#E8EDFF",
            font=("Segoe UI", 9), command=self._playlist_folder_changed).pack(side="left")
        tk.Checkbutton(opts, text="إضافة رقم ترتيب لاسم الملف (01، 02...)", variable=self.numbering_var,
            bg="#F7F9FD", fg=INK, activebackground="#F7F9FD", selectcolor="#E8EDFF",
            font=("Segoe UI", 9), command=self._numbering_changed).pack(side="left", padx=(20, 0))
        self.playlist_options.pack_forget()

        folder_card = self._card(content)
        tk.Label(folder_card, text="مجلد الحفظ", font=("Segoe UI", 10, "bold"), fg=INK, bg=CARD).pack(anchor="w")
        folder_row = tk.Frame(folder_card, bg=CARD); folder_row.pack(fill="x", pady=(8, 0))
        self.folder_var = tk.StringVar(value=self.output_dir)
        self.folder_entry = tk.Entry(folder_row, textvariable=self.folder_var, font=("Segoe UI", 10), bg="#F8FAFD",
            fg=INK, relief="flat", highlightthickness=1, highlightbackground=BORDER)
        self.folder_entry.pack(side="left", fill="x", expand=True, ipady=10, padx=(0, 9))
        self.folder_entry.bind("<KeyPress>", self._folder_keypress); self.folder_entry.bind("<FocusOut>", self._folder_focus_out, add="+")
        tk.Button(folder_row, text="اختيار مجلد", command=self._choose_folder, font=("Segoe UI", 9, "bold"),
            bg="#EEF2F7", fg=INK, activebackground="#E3E9F2", relief="flat", cursor="hand2", padx=16, pady=8).pack(side="left")

        action_row = tk.Frame(content, bg=BG); action_row.pack(fill="x", pady=(1, 14))
        self.download_btn = tk.Button(action_row, text="▶  بدء التنزيل", command=self._start_download,
            font=("Segoe UI", 11, "bold"), bg=ACCENT, fg="white", activebackground=ACCENT_DARK,
            activeforeground="white", relief="flat", cursor="hand2", padx=28, pady=13)
        self.download_btn.pack(side="left")
        self.cancel_btn = tk.Button(action_row, text="إيقاف", command=self._cancel_download,
            font=("Segoe UI", 10, "bold"), bg="#FDECEC", fg="#B42318", activebackground="#FBD5D5",
            relief="flat", cursor="hand2", padx=20, pady=13, state="disabled")
        self.cancel_btn.pack(side="left", padx=(10, 0))
        tk.Button(action_row, text="فتح مجلد الحفظ", command=self._open_folder, font=("Segoe UI", 10, "bold"),
            bg="#E8EDF5", fg=INK, activebackground="#DDE4EF", relief="flat", cursor="hand2", padx=18, pady=13).pack(side="left", padx=10)

        progress_card = self._card(content)
        status_row = tk.Frame(progress_card, bg=CARD); status_row.pack(fill="x")
        tk.Label(status_row, text="حالة التنزيل", font=("Segoe UI", 10, "bold"), fg=INK, bg=CARD).pack(side="left")
        self.progress_percent = tk.Label(status_row, text="0%", font=("Segoe UI", 10, "bold"), fg=ACCENT, bg=CARD)
        self.progress_percent.pack(side="right")
        self.progress = ttk.Progressbar(progress_card, mode="determinate", maximum=100)
        self.progress.pack(fill="x", pady=(10, 7))
        self.status_var = tk.StringVar(value="جاهز")
        tk.Label(progress_card, textvariable=self.status_var, font=("Segoe UI", 9), fg=MUTED, bg=CARD, anchor="w").pack(fill="x")

        log_card = self._card(content)
        log_header = tk.Frame(log_card, bg=CARD); log_header.pack(fill="x")
        tk.Label(log_header, text="سجل التنزيل", font=("Segoe UI", 10, "bold"), fg=INK, bg=CARD).pack(side="left")
        tk.Button(log_header, text="مسح", command=self._clear_log, font=("Segoe UI", 9), bg=CARD, fg=MUTED,
            activebackground=CARD, relief="flat", cursor="hand2").pack(side="right")
        log_frame = tk.Frame(log_card, bg=CARD); log_frame.pack(fill="both", expand=True, pady=(8, 0))
        self.log = tk.Text(log_frame, height=4, wrap="word", font=("Consolas", 9), bg="#F8FAFD",
            fg="#53627A", relief="flat", borderwidth=0, state="disabled")
        scrollbar = ttk.Scrollbar(log_frame, command=self.log.yview); self.log.configure(yscrollcommand=scrollbar.set)
        self.log.pack(side="left", fill="both", expand=True); scrollbar.pack(side="right", fill="y")
        tk.Label(content, text="نزّل فقط المحتوى الذي تملكه أو لديك إذن بحفظه.",
                 font=("Segoe UI", 8), fg=MUTED, bg=BG).pack(anchor="center", pady=(0, 12))
        self._mode_changed()

    def _mode_changed(self, _event=None):
        try:
            is_playlist = self.mode_tabs.index(self.mode_tabs.select()) == 1
        except tk.TclError:
            is_playlist = False
        if self.busy and is_playlist != self._last_playlist:
            if not self._ask_stop_for_change("تغيير نوع التنزيل"):
                self.mode_tabs.select(self.playlist_tab if self._last_playlist else self.single_tab)
                return
            self.cancel_event.set()
        self.playlist_var.set(is_playlist)
        if is_playlist:
            self.playlist_options.pack(fill="x", pady=(13, 0))
        else:
            self.playlist_options.pack_forget()
        self._refresh_size_labels()
        url = self.url_var.get().strip()
        if url and not self.busy:
            self._url_changed()

    def _card(self, parent):
        card = tk.Frame(parent, bg=CARD, highlightthickness=1, highlightbackground=BORDER)
        card.pack(fill="x", pady=(0, 12))
        inner = tk.Frame(card, bg=CARD)
        inner.pack(fill="both", expand=True, padx=18, pady=15)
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
        if self._changing_controls: return
        value = self.url_var.get().strip()
        if self.busy and value != self._download_url and self._busy_url_change_denied:
            self._changing_controls = True
            self.url_var.set(self._download_url)
            self._changing_controls = False
            return
        if self.busy and value != self._download_url and not self._busy_url_change_approved:
            if not self._ask_stop_for_change("تغيير الرابط"):
                self._busy_url_change_denied = True
                self._changing_controls = True
                self.url_var.set(self._download_url)
                self._changing_controls = False
                return
            self._busy_url_change_approved = True
            self.cancel_event.set()
            self.status_var.set("جارٍ إيقاف التنزيل لتغيير الرابط...")
        if self.preview_after_id:
            try: self.root.after_cancel(self.preview_after_id)
            except tk.TclError: pass
            self.preview_after_id = None
        self.preview_token += 1
        token = self.preview_token
        if not value:
            self.preview_title.configure(text="أضف رابط فيديو لعرض المعاينة")
            self.preview_channel.configure(text="اسم القناة سيظهر هنا")
            self.preview_duration.configure(text="المدة: —")
            self.preview_status.configure(text="بانتظار رابط الفيديو", fg=ACCENT)
            self.thumb_label.configure(image="", text="▶", width=19, height=6)
            self.preview_photo = None
            self.preview_info = None
            self.current_playlist_info = None
            self.quality_sizes = {}
            self._clear_playlist_rows()
            self.playlist_total_var.set("إجمالي القائمة: —")
            self._refresh_size_labels()
            return
        self.preview_title.configure(text="جارٍ جلب بيانات الرابط الجديد...")
        self.preview_channel.configure(text="يتم التحقق من الرابط")
        self.preview_duration.configure(text="المدة: —")
        self.preview_status.configure(text="جاري تحميل المعاينة", fg=ACCENT)
        self.thumb_label.configure(image="", text="▶", width=19, height=6)
        self.preview_photo = None
        self.preview_info = None
        self.current_playlist_info = None
        self.quality_sizes = {}
        self._clear_playlist_rows()
        self.playlist_total_var.set("إجمالي القائمة: جارٍ التحليل...")
        self.quality_size_label.configure(text="الحجم المتوقع: جارٍ الحساب...")
        self.size_summary.configure(text="جارٍ تقدير أحجام الجودة...")
        if not value.startswith(("https://", "http://")):
            self.preview_title.configure(text="الرابط لا يبدو صالحًا")
            self.preview_status.configure(text="تأكد من نسخ رابط YouTube كاملًا", fg="#C24141")
            self._refresh_size_labels()
            return
        self.preview_after_id = self.root.after(650, lambda: self._fetch_preview(value, token, self.playlist_var.get()))

    def _fetch_preview(self, url, token, playlist_enabled):
        self.preview_after_id = None
        threading.Thread(target=self._preview_worker, args=(url, token, playlist_enabled), daemon=True).start()

    def _preview_worker(self, url, token, playlist_enabled):
        try:
            is_playlist_url = playlist_enabled and bool(re.search(r"[?&]list=", url))
            options = {"quiet": True, "no_warnings": True, "skip_download": True,
                       "noplaylist": not playlist_enabled, "extract_flat": False,
                       "ignoreerrors": True}
            with yt_dlp.YoutubeDL(options) as ydl:
                info = ydl.extract_info(url, download=False)
            if not isinstance(info, dict):
                raise ValueError("تعذر قراءة معلومات الرابط.")
            entries = info.get("entries")
            if entries is not None:
                entries = list(entries)
                info["entries"] = entries
            first_video = next((item for item in entries or [] if isinstance(item, dict)), None)
            preview = first_video if is_playlist_url and first_video else info
            sizes = self._estimate_quality_sizes(info)
            title = preview.get("title") or info.get("title") or "عنوان غير متاح"
            channel = preview.get("channel") or preview.get("uploader") or info.get("uploader") or "القناة غير متاحة"
            duration_text = self._format_duration(preview.get("duration"))
            thumb = None
            thumb_url = preview.get("thumbnail")
            if thumb_url:
                try:
                    request = urllib.request.Request(thumb_url, headers={"User-Agent": "Mozilla/5.0"})
                    with urllib.request.urlopen(request, timeout=12) as response:
                        thumb = response.read(2_000_000)
                except Exception:
                    thumb = None
            self.events.put(("preview", token, url, title, channel, duration_text, thumb, None, sizes, info))
        except Exception as exc:
            self.events.put(("preview", token, url, "", "", "—", None, str(exc), {}, None))

    @staticmethod
    def _format_duration(seconds):
        if seconds is None:
            return "—"
        seconds = int(seconds)
        hours, remainder = divmod(seconds, 3600)
        minutes, seconds = divmod(remainder, 60)
        return f"{hours:d}:{minutes:02d}:{seconds:02d}" if hours else f"{minutes:02d}:{seconds:02d}"

    def _show_preview(self, event):
        _, token, url, title, channel, duration, thumb, error, sizes, info = event
        if token != self.preview_token or url != self.url_var.get().strip():
            return
        if error:
            self.preview_info = None
            self.current_playlist_info = None
            self.quality_sizes = {}
            self._clear_playlist_rows()
            self._refresh_size_labels()
            self.preview_title.configure(text="تعذر جلب معاينة الرابط")
            self.preview_channel.configure(text="قد يكون الرابط خاصًا أو غير مدعوم")
            self.preview_duration.configure(text="المدة: —")
            self.preview_status.configure(text="راجع الرابط وحاول مرة أخرى", fg="#C24141")
            self._log(f"تعذر عرض المعاينة: {error}")
            return
        self.preview_info = info
        self.current_playlist_info = info if isinstance(info, dict) and info.get("entries") else None
        self.quality_sizes = sizes
        self._refresh_size_labels()
        self.preview_title.configure(text=title)
        self.preview_channel.configure(text=channel)
        self.preview_duration.configure(text=f"المدة: {duration}")
        entries = info.get("entries") if isinstance(info, dict) else None
        if entries:
            valid_entries = [entry for entry in entries if isinstance(entry, dict)]
            self.preview_status.configure(text=f"Playlist جاهزة • {len(entries)} فيديو • المعاينة لأول فيديو", fg=GREEN)
            self._populate_playlist_rows(valid_entries[1:])
        else:
            self.preview_status.configure(text="تم التحقق من الرابط ✓", fg=GREEN)
            self._clear_playlist_rows()
            self.playlist_total_var.set("إجمالي القائمة: —")
        if thumb:
            try:
                image = Image.open(io.BytesIO(thumb)).convert("RGB")
                image.thumbnail((220, 130), Image.Resampling.LANCZOS)
                self.preview_photo = ImageTk.PhotoImage(image)
                self.thumb_label.configure(image=self.preview_photo, text="", width=220, height=130)
            except Exception:
                self.thumb_label.configure(image="", text="▶")
        else:
            self.thumb_label.configure(image="", text="▶")

    def _clear_playlist_rows(self):
        if hasattr(self, "playlist_tree"):
            for item in self.playlist_tree.get_children():
                self.playlist_tree.delete(item)

    def _populate_playlist_rows(self, entries):
        self._clear_playlist_rows()
        for index, video in enumerate(entries, start=2):
            sizes = self._estimate_quality_sizes(video)
            values = (
                f"{index:02d}. {video.get('title') or 'عنوان غير متاح'}",
                self._format_duration(video.get("duration")),
                self._format_size(sizes.get("أفضل جودة")),
                self._format_size(sizes.get("1080p")),
                self._format_size(sizes.get("720p")),
                self._format_size(sizes.get("480p")),
                self._format_size(sizes.get("360p")),
                self._format_size(sizes.get("الصوت فقط (MP3)")),
            )
            self.playlist_tree.insert("", "end", values=values)
        total = " | ".join(f"{q}: {self._format_size(self.quality_sizes.get(q))}"
                          for q in ("أفضل جودة", "1080p", "720p", "480p", "360p", "الصوت فقط (MP3)"))
        self.playlist_total_var.set(f"إجمالي كل فيديوهات القائمة (تقريبي): {total}")

    @staticmethod
    def _format_size(value):
        if not value or value <= 0:
            return "—"
        value=float(value)
        for unit in ("B","KB","MB","GB","TB"):
            if value < 1024 or unit == "TB":
                return f"{value:.1f} {unit}" if unit != "B" else f"{int(value)} B"
            value /= 1024
        return "—"

    def _estimate_quality_sizes(self, info):
        caps = {"أفضل جودة": None, "1080p": 1080, "720p": 720, "480p": 480, "360p": 360}
        entries = info.get("entries") if isinstance(info, dict) else None
        if entries is not None and not isinstance(entries, list):
            entries = list(entries)
        videos = [entry for entry in entries if isinstance(entry, dict)] if entries is not None else [info]
        expected_count = len(entries) if entries is not None else len(videos)
        totals = {key: 0 for key in caps}
        known = {key: 0 for key in caps}
        audio_total = 0
        audio_known = 0
        for video in videos:
            formats = video.get("formats") or []
            audio_formats = [x for x in formats if x.get("vcodec") == "none" and x.get("acodec") not in (None, "none")]
            audio_formats.sort(key=lambda x: (x.get("abr") or 0, x.get("filesize") or x.get("filesize_approx") or 0), reverse=True)
            duration = video.get("duration") or 0
            def estimated_bytes(fmt):
                exact = fmt.get("filesize") or fmt.get("filesize_approx")
                if exact:
                    return exact
                bitrate = fmt.get("tbr") or fmt.get("abr")
                return int(duration * bitrate * 1000 / 8) if duration and bitrate else None
            audio_size = next((estimated_bytes(x) for x in audio_formats if estimated_bytes(x)), None)
            if audio_size:
                audio_total += audio_size
                audio_known += 1
            for label, cap in caps.items():
                candidates = [x for x in formats if x.get("vcodec") not in (None, "none") and
                              (cap is None or (x.get("height") is not None and x.get("height") <= cap))]
                if not candidates: continue
                candidates.sort(key=lambda x: (x.get("height") or 0, x.get("acodec") not in (None, "none"), x.get("tbr") or 0), reverse=True)
                chosen = candidates[0]
                video_size = estimated_bytes(chosen)
                if not video_size: continue
                if chosen.get("acodec") not in (None, "none"): estimate = video_size
                elif audio_size: estimate = video_size + audio_size
                else: continue
                totals[label] += estimate
                known[label] += 1
        result = {label: totals[label] if expected_count and known[label] == expected_count else None for label in caps}
        mp3_total = sum(int((video.get("duration") or 0) * 192000 / 8) for video in videos if video.get("duration"))
        mp3_known = sum(1 for video in videos if video.get("duration"))
        result["الصوت فقط (MP3)"] = mp3_total if expected_count and mp3_known == expected_count else (audio_total if expected_count and audio_known == expected_count else None)
        return result

    def _refresh_size_labels(self):
        if not hasattr(self, "quality"):
            return
        qualities = ["أفضل جودة", "1080p", "720p", "480p", "360p", "الصوت فقط (MP3)"]
        selected_value = self.quality_var.get()
        current_quality = self.quality_display_map.get(selected_value, selected_value)
        self.quality_display_map = {}
        display_values = []
        for quality in qualities:
            raw_size = self.quality_sizes.get(quality)
            size = self._format_size(raw_size) if raw_size else "غير متاح"
            label = f"{quality}  |  {size}"
            self.quality_display_map[label] = quality
            display_values.append(label)
        selected_label = next((label for label, key in self.quality_display_map.items() if key == current_quality), display_values[0])
        self.quality.configure(values=display_values)
        if self.quality_var.get() != selected_label:
            self.quality_var.set(selected_label)
        chosen_size = self._format_size(self.quality_sizes.get(current_quality)) if self.quality_sizes.get(current_quality) else "غير متاح"
        self.quality_size_label.configure(text=f"الحجم المتوقع للجودة المختارة: {chosen_size} (تقريبي)")
        self.size_summary.configure(text="حجم كل جودة ظاهر بجانب اسمها. في الـ Playlist الحجم الإجمالي محسوب لكل الفيديوهات؛ الشرطة تعني أن المصدر لم يوفّر حجمًا موثوقًا.")

    def _quality_changed(self, _event=None):
        quality = self.quality_display_map.get(self.quality_var.get(), self.quality_var.get())
        if self.busy and quality != self._last_quality:
            if not self._ask_stop_for_change("تغيير الجودة"):
                self._changing_controls = True
                old_label = next((label for label, key in self.quality_display_map.items() if key == self._last_quality), "")
                self.quality_var.set(old_label)
                self._changing_controls = False
                return
            self._last_quality = quality
        self._refresh_size_labels()

    def _playlist_changed(self):
        self._mode_changed()

    def _numbering_changed(self):
        if not self.playlist_var.get():
            self.numbering_var.set(False)
            return
        if self.busy and self.numbering_var.get() != self._last_numbering:
            if not self._ask_stop_for_change("تغيير ترقيم الملفات"):
                self.numbering_var.set(self._last_numbering)
                return
            self.cancel_event.set()

    def _playlist_folder_changed(self):
        if self.busy and self.playlist_folder_var.get() != getattr(self, "_last_playlist_folder", True):
            if not self._ask_stop_for_change("تغيير إعداد مجلد القائمة"):
                self.playlist_folder_var.set(getattr(self, "_last_playlist_folder", True))
                return
            self.cancel_event.set()

    def _url_focus_out(self, _event=None):
        self._busy_url_change_denied = False

    def _folder_focus_out(self, _event=None):
        self._busy_folder_change_denied = False

    def _folder_keypress(self, _event=None):
        if not self.busy or self._busy_folder_change_approved: return None
        if self._busy_folder_change_denied: return "break"
        if not self._ask_stop_for_change("تغيير مجلد الحفظ"):
            self._busy_folder_change_denied = True
            return "break"
        self._busy_folder_change_approved = True
        self.cancel_event.set()
        self.status_var.set("جارٍ إيقاف التنزيل لتغيير مجلد الحفظ...")
        return None

    def _ask_stop_for_change(self, change_name):
        answer=messagebox.askyesno(APP_NAME,
            f"فيه تنزيل شغال. هل تريد إيقاف التنزيل الحالي لتطبيق {change_name}؟\n\n"
            "اختيار «لا» هيخلّي التنزيل يكمل والإعداد الحالي يفضل كما هو.")
        if answer:
            self.cancel_event.set()
            self.status_var.set("جارٍ إيقاف التنزيل لتطبيق التغيير...")
        return answer

    def _cancel_download(self):
        if not self.busy:
            return
        if messagebox.askyesno(APP_NAME,"هل تريد إيقاف التنزيل الحالي؟"):
            self.cancel_event.set()
            self.status_var.set("جارٍ إيقاف التنزيل...")
            self._log("طلب المستخدم إيقاف التنزيل.")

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
        if self.busy and not self._busy_folder_change_approved:
            if not self._ask_stop_for_change("تغيير مجلد الحفظ"): return
            self._busy_folder_change_approved = True
            self.cancel_event.set()
            self.status_var.set("جارٍ إيقاف التنزيل لتغيير مجلد الحفظ...")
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

    def _postprocessor_hook(self, data):
        if data.get("status") != "finished":
            return
        info = data.get("info_dict") or {}
        path = info.get("filepath")
        if path:
            candidate = Path(path)
            if candidate.suffix.lower() not in (".part", ".ytdl") and not re.search(r"\.f\d+(?=\.[^.]+$)", candidate.name):
                self.final_downloaded_paths.add(str(candidate))

    def _progress_hook(self, data):
        if self.cancel_event.is_set():
            raise yt_dlp.utils.DownloadError("تم إيقاف التنزيل بناءً على طلب المستخدم.")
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

    @staticmethod
    def _video_format_selector(max_height):
        height_filter = f"[height<={max_height}]" if max_height else ""
        mp4_filter = f"[ext=mp4]{height_filter}" if height_filter else "[ext=mp4]"
        # Always pair video-only formats with audio; never prefer a silent MP4 by itself.
        return (
            f"bestvideo{mp4_filter}+bestaudio[ext=m4a]/"
            f"bestvideo{height_filter}+bestaudio/best{height_filter}"
        )

    def _start_download(self):
        if self.busy:
            return
        url = self.url_var.get().strip()
        if not url.startswith(("https://", "http://")):
            messagebox.showwarning(APP_NAME, "أدخل رابط فيديو صحيحًا.")
            return
        if self.playlist_var.get() and not re.search(r"[?&]list=", url):
            messagebox.showwarning(APP_NAME, "تبويب Playlist محتاج رابط قائمة تشغيل يحتوي على list=.")
            return
        folder = Path(self.folder_var.get()).expanduser()
        try:
            folder.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            messagebox.showerror(APP_NAME, f"تعذر إنشاء مجلد التنزيل:\n{exc}")
            return

        quality = self.quality_display_map.get(self.quality_var.get(), self.quality_var.get())
        if quality == "الصوت فقط (MP3)":
            fmt = "bestaudio/best"
            postprocessors = [{"key": "FFmpegExtractAudio", "preferredcodec": "mp3", "preferredquality": "192"}]
        else:
            max_height = {"1080p": 1080, "720p": 720, "480p": 480, "360p": 360}.get(quality)
            fmt = self._video_format_selector(max_height)
            postprocessors = []

        bundled_ffmpeg_dir = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent)) / "ffmpeg"
        ffmpeg_location = str(bundled_ffmpeg_dir) if (bundled_ffmpeg_dir / "ffmpeg.exe").exists() else shutil.which("ffmpeg")
        self.downloaded_paths.clear()
        self.final_downloaded_paths = set()
        self._download_root = folder
        playlist_url = bool(re.search(r"[?&]list=", url))
        preview_is_playlist = bool(isinstance(self.preview_info, dict) and (self.preview_info.get("_type") == "playlist" or self.preview_info.get("entries")))
        is_playlist = self.playlist_var.get() and (playlist_url or preview_is_playlist)
        if is_playlist:
            playlist_base = folder / "%(playlist_title)s" if self.playlist_folder_var.get() else folder
            if self.numbering_var.get():
                output_template = str(playlist_base / "%(playlist_index)02d - %(title).160B [%(id)s].%(ext)s")
            else:
                output_template = str(playlist_base / "%(title).160B [%(id)s].%(ext)s")
        else:
            output_template = str(folder / "%(title).160B [%(id)s].%(ext)s")
        options = {
            "format": fmt,
            "outtmpl": output_template,
            "noplaylist": not is_playlist,
            "progress_hooks": [self._progress_hook],
            "postprocessor_hooks": [self._postprocessor_hook],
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
        self.cancel_event.clear()
        self._download_url = url
        self._busy_url_change_approved = False
        self._busy_url_change_denied = False
        self._busy_folder_change_approved = False
        self._busy_folder_change_denied = False
        self._last_url = url
        self._last_folder = self.folder_var.get()
        self._last_quality = quality
        self._last_playlist = self.playlist_var.get()
        self._last_numbering = self.numbering_var.get()
        self._last_playlist_folder = self.playlist_folder_var.get()
        self.download_btn.configure(state="disabled", text="جارٍ التنزيل...")
        self.cancel_btn.configure(state="normal")
        self.progress.configure(value=0)
        self.progress_percent.configure(text="0%")
        self.status_var.set("جارٍ بدء التنزيل...")
        self._log(f"بدء التنزيل: {url}")
        threading.Thread(target=self._download_worker, args=(url, options, folder, quality), daemon=True).start()

    def _download_worker(self, url, options, folder, quality):
        started_at = time.time()
        before = {}
        try:
            for path in folder.rglob("*"):
                if path.is_file():
                    try:
                        stat = path.stat()
                        before[str(path.resolve())] = (stat.st_mtime, stat.st_size)
                    except OSError:
                        pass
            with yt_dlp.YoutubeDL(options) as downloader:
                info = downloader.extract_info(url, download=True)
                result = 0 if info else 1
                self._collect_final_paths(info)
            if self.cancel_event.is_set():
                self.events.put(("done", False, "تم إيقاف التنزيل بناءً على طلب المستخدم.", "cancelled"))
            else:
                if result == 0:
                    self._discover_completed_files(folder, before, started_at)
                    if quality != "الصوت فقط (MP3)":
                        self._cleanup_format_fragments()
                self.events.put(("done", result == 0, "اكتمل التنزيل بنجاح." if result == 0 else "انتهت العملية مع وجود مشكلة.", "success" if result == 0 else "error"))
        except Exception as exc:
            cancelled=self.cancel_event.is_set() or "تم إيقاف التنزيل" in str(exc)
            self.events.put(("done", False, "تم إيقاف التنزيل." if cancelled else str(exc), "cancelled" if cancelled else "error"))

    def _collect_final_paths(self, info):
        if not isinstance(info, dict):
            return
        final_path = info.get("filepath")
        if final_path:
            path = Path(final_path)
            if path.exists() and path.is_file() and not re.search(r"\.f\d+(?=\.[^.]+$)", path.name):
                self.final_downloaded_paths.add(str(path))
        entries = info.get("entries")
        if isinstance(entries, (list, tuple)):
            for entry in entries:
                self._collect_final_paths(entry)

    def _discover_completed_files(self, folder, before, started_at):
        allowed = {".mp4", ".mkv", ".webm", ".mov", ".avi", ".mp3", ".m4a", ".opus", ".wav"}
        for path in folder.rglob("*"):
            if not path.is_file() or path.suffix.lower() not in allowed:
                continue
            if re.search(r"\.f\d+(?=\.[^.]+$)", path.name) or path.name.endswith((".part", ".ytdl")):
                continue
            try:
                stat = path.stat()
                old = before.get(str(path.resolve()))
                if old is None or stat.st_mtime >= started_at - 2 or old != (stat.st_mtime, stat.st_size):
                    self.final_downloaded_paths.add(str(path))
            except OSError:
                continue

    def _cleanup_format_fragments(self):
        root = getattr(self, "_download_root", None)
        candidates = set(self.downloaded_paths)
        if root and root.exists():
            candidates.update(str(path) for path in root.rglob("*") if path.is_file())
        for raw_path in tuple(candidates):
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

    def _show_completion_dialog(self):
        paths = sorted(Path(p) for p in self.final_downloaded_paths if Path(p).exists())
        target_folder = paths[0].parent if paths else Path(self.folder_var.get()).expanduser()
        dialog = tk.Toplevel(self.root)
        dialog.title("اكتمل التنزيل")
        dialog.configure(bg=CARD)
        dialog.transient(self.root)
        dialog.resizable(False, False)
        dialog.grab_set()
        frame = tk.Frame(dialog, bg=CARD, padx=24, pady=20)
        frame.pack(fill="both", expand=True)
        tk.Label(frame, text="✓", font=("Segoe UI", 26, "bold"), fg=GREEN, bg=CARD).pack()
        tk.Label(frame, text="اكتمل التنزيل بنجاح", font=("Segoe UI", 14, "bold"), fg=INK, bg=CARD).pack(pady=(4, 6))
        tk.Label(frame, text=f"تم تنزيل {len(paths)} ملف." if paths else "تم حفظ الملفات في مجلد التنزيل المحدد.",
                 font=("Segoe UI", 10), fg=MUTED, bg=CARD).pack(pady=(0, 16))

        def browse_downloads():
            try:
                if len(paths) == 1:
                    import subprocess
                    subprocess.Popen(["explorer.exe", "/select,", str(paths[0])])
                else:
                    os.startfile(str(target_folder))
            except Exception as exc:
                messagebox.showerror(APP_NAME, f"تعذر فتح مكان الملفات:\n{exc}", parent=dialog)

        buttons = tk.Frame(frame, bg=CARD)
        buttons.pack(fill="x")
        tk.Button(buttons, text="استعراض الملفات", command=browse_downloads, bg=ACCENT, fg="white",
                  activebackground=ACCENT_DARK, activeforeground="white", relief="flat",
                  padx=16, pady=8, font=("Segoe UI", 10, "bold")).pack(side="right")
        tk.Button(buttons, text="موافق", command=dialog.destroy, bg="#E9EEF6", fg=INK,
                  activebackground="#DDE5F0", relief="flat", padx=18, pady=8,
                  font=("Segoe UI", 10)).pack(side="right", padx=(0, 8))
        dialog.update_idletasks()
        x = self.root.winfo_rootx() + (self.root.winfo_width() - dialog.winfo_width()) // 2
        y = self.root.winfo_rooty() + (self.root.winfo_height() - dialog.winfo_height()) // 2
        dialog.geometry(f"+{max(0,x)}+{max(0,y)}")
        dialog.wait_window()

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
                    self.cancel_event.clear()
                    self._busy_url_change_approved = False
                    self._busy_url_change_denied = False
                    self._busy_folder_change_approved = False
                    self._busy_folder_change_denied = False
                    self.download_btn.configure(state="normal", text="▶   بدء التنزيل")
                    self.cancel_btn.configure(state="disabled")
                    self.status_var.set(event[2])
                    self._log(event[2])
                    outcome=event[3] if len(event)>3 else ("success" if event[1] else "error")
                    if outcome == "success" and event[1]:
                        self.progress.configure(value=100)
                        self.progress_percent.configure(text="100%")
                        self.root.bell()
                        self._show_completion_dialog()
                    elif outcome == "cancelled":
                        self.status_var.set("تم إيقاف التنزيل.")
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
