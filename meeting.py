"""Sondar meeting notes: the whole meeting written down (you on the mic, everyone else from the speakers), with a
screenshot offered when a new slide appears. Taking it is always optional: Skip, or just ignore it.

  Alt+Shift+M   start / end meeting notes (also in the tray menu)
  Alt+Shift+S   take a screenshot now, during a meeting

The overlay sits in the top-right corner and is hidden from screen sharing and recordings
(SetWindowDisplayAffinity WDA_EXCLUDEFROMCAPTURE). It never takes focus away from the meeting.

Everything is saved as it happens in %USERPROFILE%\\.sondar\\meetings\\<date>-<id>\\ (meeting.json, notes.md,
shots\\*.jpg), so a crash or restart never loses the transcript. Signed in, the finished meeting is also saved to
the Sondar account (unless turned off on the website) and opens there.
"""
import array
import asyncio
import ctypes
import ctypes.wintypes as wt
import datetime
import io
import json
import os
import re
import threading
import time
import tkinter as tk
import urllib.parse
import urllib.request
import uuid
import webbrowser

from PIL import Image, ImageChops, ImageDraw, ImageGrab, ImageStat
from websockets.asyncio.client import connect

S = None                                   # the sondar module (bind() sets it; it runs as __main__)


def bind(module):
    global S
    S = module


user32 = ctypes.windll.user32
user32.SetWindowDisplayAffinity.argtypes = [ctypes.c_void_p, wt.DWORD]
user32.GetForegroundWindow.restype = ctypes.c_void_p
user32.MonitorFromWindow.argtypes = [ctypes.c_void_p, wt.DWORD]
user32.MonitorFromWindow.restype = ctypes.c_void_p
user32.GetWindowTextLengthW.argtypes = [ctypes.c_void_p]
user32.GetWindowTextW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_int]
user32.IsWindowVisible.argtypes = [ctypes.c_void_p]

WDA_EXCLUDEFROMCAPTURE = 0x11
SUGGEST_SECONDS = 12                       # an unanswered screenshot offer goes away by itself (counts as Skip)
NOTES_MODEL = "openai/gpt-oss-120b"
SHOT_CHOICES = {"sharing": "When I share my screen", "always": "Whenever slides change in a meeting", "off": "Never"}

# Browsers and meeting apps put up a small bar while you share: "meet.google.com is sharing your screen.",
# Zoom's "You are screen sharing", Teams' sharing toolbar.
SHARING = re.compile(r"is sharing (your|a|this|the) (screen|window|tab)|you are (screen )?sharing|you're sharing|"
                     r"sharing (control|tool) ?bar|you are presenting|you're presenting", re.I)
MEETING_APPS = [("Google Meet", re.compile(r"^Meet\b|meet\.google\.com|Google Meet", re.I)),
                ("Microsoft Teams", re.compile(r"Microsoft Teams", re.I)),
                ("Zoom", re.compile(r"\bZoom\b", re.I)),
                ("Webex", re.compile(r"Webex", re.I)),
                ("Slack huddle", re.compile(r"huddle", re.I))]

NOTES_PROMPT = """You write the minutes of a work meeting from its transcript. Each line is "[mm:ss] Speaker: text". "You" is the person who recorded the meeting; "Them" or "Speaker N" are the others. The transcript is machine-made: fix obvious mishearings from context, but never invent facts, names, numbers or dates.

Reply with JSON only, in this shape:
{"title": "short meeting title, at most 8 words", "summary": "2-4 plain sentences", "decisions": ["..."], "actions": [{"text": "what needs doing", "owner": "who, or empty"}], "topics": [{"title": "short topic", "at": "mm:ss"}]}

Write in English even where people spoke Hindi. Keep every item short and specific. Use empty lists when there is nothing."""


# ---------------------------------------------------------------- Windows helpers

class MONITORINFO(ctypes.Structure):
    _fields_ = [("cbSize", wt.DWORD), ("rcMonitor", wt.RECT), ("rcWork", wt.RECT), ("dwFlags", wt.DWORD)]


def window_text(h):
    n = user32.GetWindowTextLengthW(h)
    if not n:
        return ""
    b = ctypes.create_unicode_buffer(n + 1)
    user32.GetWindowTextW(h, b, n + 1)
    return b.value


def window_titles():
    titles = []

    @ctypes.WINFUNCTYPE(wt.BOOL, ctypes.c_void_p, wt.LPARAM)
    def each(h, _):
        if user32.IsWindowVisible(h):
            t = window_text(h)
            if t:
                titles.append(t)
        return True

    user32.EnumWindows(each, 0)
    return titles


def sharing_now():
    return any(SHARING.search(t) for t in window_titles())


def foreground():
    """(title, monitor rect) of the window in front: the screen people are most likely looking at or sharing."""
    h = user32.GetForegroundWindow()
    mi = MONITORINFO()
    mi.cbSize = ctypes.sizeof(MONITORINFO)
    user32.GetMonitorInfoW(user32.MonitorFromWindow(h, 2), ctypes.byref(mi))
    r = mi.rcMonitor
    return window_text(h) if h else "", (r.left, r.top, r.right, r.bottom)


def meeting_app(title):
    for name, pat in MEETING_APPS:
        if pat.search(title or ""):
            return name
    return ""


def guess_title(title):
    for pat in (r"^Meet\s*[-–]\s*(.+?)(?:\s*[-–]\s*(?:Google Chrome|Microsoft​? Edge|Brave|Opera|Firefox).*)?$",
                r"^(.+?)\s*\|\s*Microsoft Teams", r"^(.+?)\s*[-–]\s*Zoom"):
        m = re.search(pat, title or "")
        if m:
            t = m.group(1).strip()
            if t and not re.fullmatch(r"[a-z]{3}-[a-z]{4}-[a-z]{3}", t) and t.lower() not in ("meeting", "zoom meeting"):
                return t[:120]
    return ""


def clock(ms):
    s = max(0, int(ms // 1000))
    return f"{s // 3600}:{s // 60 % 60:02d}:{s % 60:02d}" if s >= 3600 else f"{s // 60:02d}:{s % 60:02d}"


def meetings_dir():
    return os.path.join(S.HOME, "meetings")


def write_json(path, data):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(data, f, ensure_ascii=False, indent=1)
    os.replace(tmp, path)


# ---------------------------------------------------------------- settings

def prefs():
    """Screenshot offers and saving to the account. Signed in, the website's choice wins."""
    local = S.load_settings()
    out = {"shot_suggest": local.get("shot_suggest", "sharing"), "save_meetings": True}
    if S.ACCOUNT.signed_in() and S.ACCOUNT.me and S.ACCOUNT.me.get("prefs"):
        p = S.ACCOUNT.me["prefs"]
        out["shot_suggest"] = p.get("shot_suggest", out["shot_suggest"])
        out["save_meetings"] = bool(p.get("save_meetings", True))
    if out["shot_suggest"] not in SHOT_CHOICES:
        out["shot_suggest"] = "sharing"
    return out


def set_shot_suggest(value):
    S.save_json(S.SETTINGS_FILE, {**S.load_settings(), "shot_suggest": value})
    if S.ACCOUNT.signed_in():
        try:
            S.ACCOUNT.call("PUT", "/api/desktop/prefs", {"shot_suggest": value})
            S.ACCOUNT.refresh_me()
        except Exception as e:
            S.log(f"meeting prefs: {e!r}")


# ---------------------------------------------------------------- picture helpers

def small_gray(img):
    return img.convert("L").resize((64, 36), Image.BILINEAR)


def moved(a, b):
    return ImageStat.Stat(ImageChops.difference(a, b)).mean[0]


def changed_share(a, b):
    """How much of the screen is different: 0..1, on the 64x36 thumbnails."""
    diff = ImageChops.difference(a, b).point(lambda v: 255 if v > 24 else 0)
    return diff.histogram()[255] / (64 * 36)


def jpeg(img, width=1920, quality=82):
    if img.width > width:
        img = img.resize((width, round(img.height * width / img.width)), Image.LANCZOS)
    buf = io.BytesIO()
    img.convert("RGB").save(buf, "JPEG", quality=quality, optimize=True)
    return buf.getvalue()


# ---------------------------------------------------------------- the overlay

FG, MUTE, AMBER, RED = (240, 240, 244, 255), (150, 150, 160, 255), (217, 134, 26, 255), (239, 68, 68, 255)
BG, EDGE = (12, 12, 14, 245), (52, 52, 58, 255)
W, PAD, HEAD_H, CARD_H = 340, 14, 72, 95


def overlay_fonts(scale, ss):
    k = scale * ss
    f = lambda size, bold=False: S.font(int(size * k), bold)
    return {"b": f(12.5, True), "s": f(11.5), "sb": f(11, True), "tag": f(9.5, True), "m": f(12.5)}


def draw_overlay(st, fonts, scale, ss=2):
    """The overlay as a picture, plus where its buttons are (in window pixels). st: what to show."""
    k = scale * ss
    u = lambda v: v * k
    height = HEAD_H + (8 + CARD_H if st.get("suggestion") or st.get("toast") else 0)
    img = Image.new("RGBA", (int(u(W)), int(u(height))), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    buttons = {}

    def rrect(x0, y0, x1, y1, r, fill, outline=None, width=1):
        d.rounded_rectangle([u(x0), u(y0), u(x1), u(y1)], radius=u(r), fill=fill, outline=outline,
                            width=max(1, int(u(width))))

    def button(name, x0, y0, x1, y1, label, kind):
        fill, text, line = {"light": ((255, 255, 255, 255), (17, 17, 17, 255), None),
                            "amber": (AMBER, (255, 255, 255, 255), None),
                            "line": ((28, 28, 32, 255), FG, (78, 78, 86, 255))}[kind]
        rrect(x0, y0, x1, y1, 8, fill, line, 1)
        d.text((u((x0 + x1) / 2), u((y0 + y1) / 2)), label, font=fonts["sb"], fill=text, anchor="mm")
        buttons[name] = tuple(int(round(v * scale)) for v in (x0, y0, x1, y1))

    def fit(text, f, room):
        if d.textlength(text, font=f) <= u(room):
            return text
        while text and d.textlength("…" + text, font=f) > u(room):
            text = text[max(1, len(text) // 40):]
        return "…" + text.lstrip()

    # --- head: recording dot, title, time, buttons; then the latest words
    rrect(0.5, 0.5, W - 0.5, HEAD_H - 0.5, 14, BG, EDGE, 1)
    phase = st.get("phase", "live")
    pulse = 0.55 + 0.45 * abs(((st.get("now", 0) * 1.2) % 2) - 1)
    dot = RED if phase == "live" else AMBER
    r = 4.5
    d.ellipse([u(PAD + 1), u(22 - r), u(PAD + 1 + 2 * r), u(22 + r)],
              fill=dot[:3] + (int(255 * (pulse if phase == "live" else 1)),))
    x = PAD + 16
    title = {"live": "Meeting notes", "notes": "Writing the notes…", "done": "Notes ready"}[phase]
    d.text((u(x), u(22)), title, font=fonts["b"], fill=FG, anchor="lm")
    x += d.textlength(title, font=fonts["b"]) / k + 8
    d.text((u(x), u(22)), clock(st.get("elapsed_ms", 0)), font=fonts["s"], fill=MUTE, anchor="lm")
    x += d.textlength(clock(st.get("elapsed_ms", 0)), font=fonts["s"]) / k + 8
    if st.get("sharing") and phase == "live":
        tw = d.textlength("SHARING", font=fonts["tag"]) / k + 10
        rrect(x, 14.5, x + tw, 29.5, 5, (60, 41, 16, 255))     # amber on black, solid (Pillow replaces, never blends)
        d.text((u(x + tw / 2), u(22)), "SHARING", font=fonts["tag"], fill=AMBER, anchor="mm")
    if phase == "live":
        button("end", W - PAD - 46, 10, W - PAD, 34, "End", "light")
        bx0, bx1 = W - PAD - 46 - 6 - 34, W - PAD - 46 - 6          # screenshot: a small camera
        button("shot", bx0, 10, bx1, 34, "", "line")
        cx_, cy_ = (bx0 + bx1) / 2, 22.5
        rrect(cx_ - 8, cy_ - 5, cx_ + 8, cy_ + 6, 2.5, None, FG, 1.3)
        rrect(cx_ - 3.5, cy_ - 7.5, cx_ + 3.5, cy_ - 5, 1, FG)
        d.ellipse([u(cx_ - 3.2), u(cy_ - 2.7), u(cx_ + 3.2), u(cy_ + 3.7)], outline=FG, width=max(1, int(u(1.3))))
    line = st.get("line")
    if line:
        who, text, live = line
        f = fonts["sb"]
        d.text((u(PAD), u(52)), who, font=f, fill=(255, 255, 255, 255) if who == "You" else AMBER, anchor="lm")
        wx = PAD + d.textlength(who, font=f) / k + 6
        d.text((u(wx), u(52)), fit(text, fonts["s"], W - PAD - wx), font=fonts["s"],
               fill=MUTE if live else (214, 214, 220, 255), anchor="lm")
    else:
        hint = {"live": "Writing down you and everyone in the meeting…",
                "notes": "Summary, decisions and action items", "done": ""}[phase]
        d.text((u(PAD), u(52)), hint, font=fonts["s"], fill=MUTE, anchor="lm")

    # --- the screenshot offer, or a short note
    y0 = HEAD_H + 8
    sug = st.get("suggestion")
    if sug:
        rrect(0.5, y0 + 0.5, W - 0.5, y0 + CARD_H - 0.5, 14, BG, EDGE, 1)
        tw_, th_ = 112, 63
        thumb = sug["thumb"].convert("RGBA").resize((int(u(tw_)), int(u(th_))), Image.LANCZOS)
        mask = Image.new("L", thumb.size, 0)
        ImageDraw.Draw(mask).rounded_rectangle([0, 0, thumb.width - 1, thumb.height - 1], radius=int(u(6)), fill=255)
        img.paste(thumb, (int(u(PAD)), int(u(y0 + PAD))), mask)
        rrect(PAD, y0 + PAD, PAD + tw_, y0 + PAD + th_, 6, None, (70, 70, 78, 255), 1)
        tx = PAD + tw_ + 12
        d.text((u(tx), u(y0 + PAD + 8)), sug.get("title", "New slide"), font=fonts["b"], fill=FG, anchor="lm")
        d.text((u(tx), u(y0 + PAD + 26)), "Save a screenshot?", font=fonts["s"], fill=MUTE, anchor="lm")
        by = y0 + PAD + th_ - 26
        button("take", tx, by, tx + 64, by + 26, "Take", "amber")
        button("skip", tx + 70, by, tx + 70 + 56, by + 26, "Skip", "line")
        frac = max(0.0, min(1.0, sug.get("left", 1.0)))
        rrect(PAD, y0 + CARD_H - 8, W - PAD, y0 + CARD_H - 5, 1.5, (40, 40, 46, 255))
        if frac > 0.01:
            rrect(PAD, y0 + CARD_H - 8, PAD + (W - 2 * PAD) * frac, y0 + CARD_H - 5, 1.5, AMBER)
    elif st.get("toast"):
        text = st["toast"]
        tw = min(W, d.textlength(text, font=fonts["s"]) / k + 26)
        rrect(W - tw, y0, W, y0 + 28, 14, BG, EDGE, 1)
        d.text((u(W - tw / 2), u(y0 + 14)), text, font=fonts["s"], fill=FG, anchor="mm")
    return img, buttons


def blit(hwnd, x, y, img):
    """Per-pixel-alpha layered window: transparent pixels let clicks through. Same drawing as Sondar's pill."""
    r, g, b, a = img.split()
    r, g, b = (ImageChops.multiply(ch, a) for ch in (r, g, b))
    data = Image.merge("RGBA", (r, g, b, a)).tobytes("raw", "BGRA")
    w, h = img.size
    bmi = S.BITMAPINFOHEADER(ctypes.sizeof(S.BITMAPINFOHEADER), w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
    screen = S.user32.GetDC(None)
    mem = S.gdi32.CreateCompatibleDC(screen)
    bits = ctypes.c_void_p()
    hbmp = S.gdi32.CreateDIBSection(mem, ctypes.byref(bmi), 0, ctypes.byref(bits), None, 0)
    try:
        if screen and mem and hbmp and bits.value:
            ctypes.memmove(bits, data, len(data))
            old = S.gdi32.SelectObject(mem, hbmp)
            S.user32.UpdateLayeredWindow(hwnd, screen, ctypes.byref(wt.POINT(x, y)), ctypes.byref(wt.SIZE(w, h)),
                                         mem, ctypes.byref(wt.POINT(0, 0)), 0,
                                         ctypes.byref(S.BLENDFUNCTION(0, 0, 255, 1)), 2)
            S.gdi32.SelectObject(mem, old)
    finally:
        if hbmp:
            S.gdi32.DeleteObject(hbmp)
        if mem:
            S.gdi32.DeleteDC(mem)
        if screen:
            S.user32.ReleaseDC(None, screen)


class Overlay:
    SS = 2

    def __init__(self, root, meeting):
        self.root, self.m = root, meeting
        self.scale = S.user32.GetDpiForSystem() / 96
        self.fonts = overlay_fonts(self.scale, self.SS)
        self.buttons = {}
        self.top = tk.Toplevel(root)
        self.top.overrideredirect(True)
        wa = wt.RECT()
        S.user32.SystemParametersInfoW(48, 0, ctypes.byref(wa), 0)
        self.x, self.y = wa.right - round((W + 16) * self.scale), wa.top + round(16 * self.scale)
        self.top.geometry(f"{round(W * self.scale)}x{round((HEAD_H + 8 + CARD_H) * self.scale)}+{self.x}+{self.y}")
        self.top.update_idletasks()
        self.hwnd = S.user32.GetParent(self.top.winfo_id())
        # layered + tool window (no taskbar button) + never activates + topmost: clicks don't steal focus
        S.user32.SetWindowLongW(self.hwnd, -20, 0x80000 | 0x80 | 0x08000000 | 0x8)
        if not user32.SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE):
            S.log("meeting overlay: could not hide it from screen capture (needs Windows 10 2004 or newer)")
        self.top.wm_attributes("-topmost", True)
        self.top.bind("<Button-1>", self.press)
        self.top.bind("<B1-Motion>", self.drag)
        self.drag_from = None
        self.last_key = None
        self.tick()

    def press(self, e):
        for name, (x0, y0, x1, y1) in self.buttons.items():
            if x0 <= e.x <= x1 and y0 <= e.y <= y1:
                self.drag_from = None
                threading.Thread(target=self.m.clicked, args=(name,), daemon=True).start()
                return
        self.drag_from = (e.x_root - self.x, e.y_root - self.y)

    def drag(self, e):
        if self.drag_from:
            self.x, self.y = e.x_root - self.drag_from[0], e.y_root - self.drag_from[1]
            self.last_key = None

    def tick(self):
        try:
            st = self.m.view()
            if st["phase"] == "gone":
                self.top.destroy()
                return
            key = json.dumps({k: v for k, v in st.items() if k not in ("suggestion", "now")}, default=str) + \
                str(int(st["now"] * 4) if st["phase"] == "live" else 0) + \
                (str(id(st["suggestion"]["thumb"])) + f"{st['suggestion']['left']:.2f}" if st.get("suggestion") else "")
            if key != self.last_key:
                self.last_key = key
                img, self.buttons = draw_overlay(st, self.fonts, self.scale, self.SS)
                img = img.resize((round(img.width / self.SS), round(img.height / self.SS)), Image.LANCZOS)
                blit(self.hwnd, self.x, self.y, img)
                S.user32.SetWindowPos(ctypes.c_void_p(self.hwnd), ctypes.c_void_p(-1), 0, 0, 0, 0, 0x13)
        except Exception as e:
            S.log(f"meeting overlay: {e!r}")
        self.root.after(80 if self.m.suggestion else 250, self.tick)


# ---------------------------------------------------------------- the meeting

class Meeting:
    def __init__(self, app):
        self.app, self.loop = app, app.loop
        self.id = str(uuid.uuid4())
        self.t0 = time.time()
        title, _ = foreground()
        self.app_name = meeting_app(title)
        self.title = guess_title(title) or ""
        stamp = datetime.datetime.now().strftime("%Y-%m-%d %H%M")
        self.dir = os.path.join(meetings_dir(), f"{stamp} {self.id[:8]}")
        os.makedirs(os.path.join(self.dir, "shots"), exist_ok=True)
        self.lock = threading.RLock()
        self.lines, self.shots = [], []
        self.partial = None                    # (who, speaker, text) still being heard
        self.speakers = set()                  # Deepgram's speaker numbers seen on the meeting side
        self.sharing = False
        self.suggestion = None                 # dict(img, thumb, until, title)
        self.toast = None                      # (text, until)
        self.phase = "live"                    # live -> notes -> done -> gone
        self.running = True
        self.dirty = True
        self.notes = None
        self.skipped = 0
        self.ended = None
        self.reconnect_them = False
        self.queues = {"me": asyncio.Queue(), "them": asyncio.Queue()}
        self.streams = []
        self.tasks = []
        self.pa = None
        self.save()
        self.open_audio()                       # first: if the mic fails, no overlay is left pretending to record
        try:
            self.overlay = Overlay(app.root, self)
        except Exception:
            for st in self.streams:             # don't leave the mic on with nobody listening
                try:
                    st.stop() if isinstance(st, S.sd.RawInputStream) else st.stop_stream()
                    st.close()
                except Exception:
                    pass
            raise
        settings = S.load_settings()
        lang = "multi" if S.mixed(settings) else settings.get("language", "en")
        self.tasks = [asyncio.run_coroutine_threadsafe(self.listen("me", S.RATE, lang), self.loop)]
        if self.them_rate:
            self.tasks.append(asyncio.run_coroutine_threadsafe(self.listen("them", self.them_rate, lang), self.loop))
        threading.Thread(target=self.watch, daemon=True).start()
        S.log(f"meeting started: {self.app_name or 'unknown app'}")

    # --- audio: your mic, and whatever the speakers play (the other people)
    def push(self, who, data):
        if self.running:
            self.loop.call_soon_threadsafe(self.queues[who].put_nowait, data)

    def open_audio(self):
        settings = S.load_settings()
        mic = S.sd.RawInputStream(samplerate=S.RATE, channels=1, dtype="int16", blocksize=1600,
                                  device=S.mic_index(settings["mic"]),
                                  callback=lambda data, frames, t, status: self.push("me", bytes(data)))
        mic.start()
        self.streams.append(mic)
        self.them_rate, self.them_device = self.open_loopback()

    def open_loopback(self):
        try:
            import pyaudiowpatch as pa
            if self.pa is None:
                self.pa = pa.PyAudio()
            dev = self.pa.get_default_wasapi_loopback()
            ch, rate = int(dev["maxInputChannels"]), int(dev["defaultSampleRate"])

            def got(data, frames, info, status):
                a = array.array("h", data)
                self.push("them", (a[0::ch] if ch > 1 else a).tobytes())      # one channel is enough for speech
                return None, pa.paContinue

            st = self.pa.open(format=pa.paInt16, channels=ch, rate=rate, input=True, input_device_index=dev["index"],
                              frames_per_buffer=rate // 10, stream_callback=got)
            st.start_stream()
            self.streams.append(st)
            return rate, dev["name"]
        except Exception as e:
            S.log(f"meeting: can't hear the speakers: {e!r}")
            self.note("Only your mic is heard: speaker sound unavailable", 5)
            return 0, None

    def check_speakers(self):
        """Headphones plugged in mid-meeting change the speakers: follow them."""
        if not self.pa or not self.them_device:
            return
        try:
            now = self.pa.get_default_wasapi_loopback()["name"]
        except Exception:
            return
        if now != self.them_device:
            S.log("meeting: speakers changed, following")
            old = [s for s in self.streams if not isinstance(s, S.sd.RawInputStream)]
            for s in old:
                try:
                    s.stop_stream(), s.close()
                except Exception:
                    pass
                self.streams.remove(s)
            rate, self.them_device = self.open_loopback()
            if rate and rate != self.them_rate:          # the stream needs the new rate: start a new connection
                self.them_rate = rate
                self.queues["them"].put_nowait(b"")      # wakes the sender; reconnect picks up the new rate
                self.reconnect_them = True

    def speech_key(self):
        if S.ACCOUNT.signed_in():          # tied to this meeting: Free gets a few meetings a week
            return S.ACCOUNT.call("POST", "/api/speech/token", {"engine": "deepgram", "meeting": self.id}, timeout=10)["token"]
        return S.load_keys().get("deepgram")

    async def listen(self, who, rate, lang):
        """One live Deepgram connection per side, reconnecting (with a fresh short-lived key) if it drops.
        Audio waits in the queue meanwhile, so nothing said during a reconnect is lost."""
        q, backoff = self.queues[who], 1
        while True:
            if who == "them":
                rate, self.reconnect_them = self.them_rate, False
            try:
                key = await asyncio.to_thread(self.speech_key)
                if not key:
                    self.note("Meeting notes need a Sondar account or a Deepgram key", 8)
                    return
                params = urllib.parse.urlencode({
                    "model": "nova-3", "language": lang, "encoding": "linear16", "sample_rate": rate, "channels": 1,
                    "smart_format": "true", "punctuate": "true", "interim_results": "true", "endpointing": 300,
                    **({"diarize": "true"} if who == "them" else {})})
                auth = f"Bearer {key}" if key.startswith("eyJ") else f"Token {key}"
                async with connect(f"wss://api.deepgram.com/v1/listen?{params}", additional_headers={"Authorization": auth},
                                   max_size=None, open_timeout=10, ping_interval=20) as ws:
                    backoff = 1

                    async def send():
                        while True:
                            try:
                                chunk = await asyncio.wait_for(q.get(), 4)
                            except asyncio.TimeoutError:
                                await ws.send(json.dumps({"type": "KeepAlive"}))   # silence: keep the line open
                                continue
                            if chunk is None or (who == "them" and self.reconnect_them):
                                await ws.send(json.dumps({"type": "CloseStream"}))
                                return
                            if chunk:
                                await ws.send(chunk)

                    sender = asyncio.create_task(send())
                    try:
                        async for raw in ws:
                            self.heard(who, json.loads(raw))
                    finally:
                        sender.cancel()
                if not self.running and q.empty():
                    return
                if not self.running:
                    continue
            except S.FreeLimit as e:
                self.note("Your Sondar account is paused. See the tray menu." if e.reason == "paused"
                          else "Free plan's weekly meetings are used up. Upgrade for more", 10)
                return
            except S.SignedOut:
                self.note("Signed out: sign in again from the tray to keep taking notes", 10)
                return
            except Exception as e:
                if not self.running:
                    return
                S.log(f"meeting {who}: {e!r}")
                await asyncio.sleep(backoff)
                backoff = min(backoff * 2, 20)

    def heard(self, who, m):
        if m.get("type") != "Results":
            return
        alt = m["channel"]["alternatives"][0]
        text = S.tidy(alt.get("transcript", ""))
        speaker = None
        if who == "them" and alt.get("words"):
            counts = {}
            for w in alt["words"]:
                if "speaker" in w:
                    counts[w["speaker"]] = counts.get(w["speaker"], 0) + 1
            speaker = max(counts, key=counts.get) if counts else None
        with self.lock:
            if m.get("is_final"):
                self.partial = None
                if text:
                    t = int((time.time() - self.t0 - float(m.get("duration", 0))) * 1000)
                    self.add_line(who, speaker, text, max(0, t))
            elif text:
                self.partial = (who, speaker, text)

    def echo(self, text, t):
        """Without headphones the mic also hears the speakers: drop 'your' lines that repeat what others said."""
        mine = set(re.findall(r"\w+", text.lower()))
        if len(mine) < 3:
            return False
        for line in reversed(self.lines[-8:]):
            if line["who"] == "them" and t - line["end"] < 15000:
                theirs = set(re.findall(r"\w+", line["text"].lower()))
                if len(mine & theirs) >= 0.6 * len(mine):
                    return True
        return False

    def add_line(self, who, speaker, text, t):
        if who == "me" and self.echo(text, t):
            return
        if speaker is not None:
            self.speakers.add(speaker)
        last = self.lines[-1] if self.lines else None
        if last and last["who"] == who and last.get("speaker") == speaker and t - last["end"] < 8000 \
                and len(last["text"]) < 600:
            last["text"] += " " + text
            last["end"] = t
        else:
            self.lines.append({"t": t, "end": t, "who": who, "speaker": speaker, "text": text})
        self.dirty = True

    def name(self, who, speaker):
        if who == "me":
            return "You"
        return f"Speaker {speaker + 1}" if speaker is not None and len(self.speakers) > 1 else "Them"

    # --- screenshots
    def watch(self):
        """Every second: is a new slide on screen? Offer a screenshot once it has settled."""
        prev = base = None
        stable, last_offer, n = 0, 0.0, 0
        while self.running:
            time.sleep(1.0)
            n += 1
            if n % 5 == 0:
                self.save_if_dirty()
            if n % 10 == 0:
                self.check_speakers()
            try:
                p = prefs()["shot_suggest"]
                self.sharing = sharing_now()
                if self.suggestion and time.time() > self.suggestion["until"]:
                    self.answer("skip")
                if p == "off" or self.suggestion:
                    continue
                title, rect = foreground()
                if not (self.sharing or (p == "always" and meeting_app(title))):
                    prev, base, stable = None, None, 0
                    continue
                img = ImageGrab.grab(bbox=rect, all_screens=True)
                small = small_gray(img)
                if prev is not None:
                    stable = stable + 1 if moved(prev, small) < 2.5 else 0
                prev = small
                if stable == 1 and time.time() - last_offer > 6:     # it just stopped changing
                    if base is None or changed_share(base, small) > 0.15:
                        base, last_offer = small, time.time()
                        thumb = img.copy()
                        thumb.thumbnail((448, 252))
                        with self.lock:
                            self.suggestion = {"img": img, "thumb": thumb, "until": time.time() + SUGGEST_SECONDS,
                                               "title": "New slide" if self.sharing else "Slide changed"}
            except Exception as e:
                S.log(f"meeting watch: {e!r}")

    def take(self, img):
        n = len(self.shots) + 1
        sid = str(uuid.uuid4())
        name = f"{n:03d}.jpg"
        with open(os.path.join(self.dir, "shots", name), "wb") as f:
            f.write(jpeg(img))
        with self.lock:
            self.shots.append({"id": sid, "file": name, "t": int((time.time() - self.t0) * 1000),
                               "w": img.width, "h": img.height})
            self.dirty = True
        self.note(f"Screenshot saved · {n} so far")
        self.save_if_dirty()

    def answer(self, choice):
        with self.lock:
            sug, self.suggestion = self.suggestion, None
        if not sug:
            return
        if choice == "take":
            self.take(sug["img"])
        else:
            self.skipped += 1

    def take_now(self):
        if not self.running:
            return
        _, rect = foreground()
        self.take(ImageGrab.grab(bbox=rect, all_screens=True))

    def clicked(self, name):
        if name in ("take", "skip"):
            self.answer(name)
        elif name == "shot":
            self.take_now()
        elif name == "end":
            self.end()

    def note(self, text, secs=2.5):
        self.toast = (text, time.time() + secs)

    # --- what the overlay shows
    def view(self):
        now = time.time()
        with self.lock:
            if self.partial:
                who, sp, text = self.partial
                line = (self.name(who, sp), text, True)
            elif self.lines:
                last = self.lines[-1]
                line = (self.name(last["who"], last.get("speaker")), last["text"], False)
            else:
                line = None
            sug = None
            if self.suggestion:
                sug = {**self.suggestion, "left": (self.suggestion["until"] - now) / SUGGEST_SECONDS}
            toast = self.toast[0] if self.toast and now < self.toast[1] else None
        return {"phase": self.phase, "now": now, "elapsed_ms": ((self.ended if self.phase != "live" else now) - self.t0) * 1000,
                "sharing": self.sharing, "line": line if self.phase == "live" else None,
                "suggestion": sug if self.phase == "live" else None, "toast": toast}

    # --- saving
    def data(self):
        with self.lock:
            return {"id": self.id, "title": self.title, "app": self.app_name,
                    "started_at": datetime.datetime.fromtimestamp(self.t0, datetime.timezone.utc).isoformat(),
                    "ended_at": datetime.datetime.fromtimestamp(self.ended, datetime.timezone.utc).isoformat()
                    if self.ended else None,
                    "transcript": [{"t": l["t"], "who": l["who"], "name": self.name(l["who"], l.get("speaker")),
                                    "text": l["text"]} for l in self.lines],
                    "shots": list(self.shots), "skipped": self.skipped, "notes": self.notes, "synced": False}

    def save(self):
        write_json(os.path.join(self.dir, "meeting.json"), self.data())
        self.dirty = False

    def save_if_dirty(self):
        if self.dirty:
            try:
                self.save()
            except Exception as e:
                S.log(f"meeting save: {e!r}")

    # --- the end
    def end(self):
        with self.lock:
            if not self.running:
                return
            self.running = False
            self.ended = time.time()
            self.phase = "notes"
            self.suggestion = None
        for s in self.streams:
            try:
                s.stop() if isinstance(s, S.sd.RawInputStream) else s.stop_stream()
                s.close()
            except Exception:
                pass
        for q in self.queues.values():
            self.loop.call_soon_threadsafe(q.put_nowait, None)
        threading.Thread(target=self.finish, daemon=True).start()

    def finish(self):
        for t in self.tasks:
            try:
                t.result(timeout=8)                   # Deepgram sends the last words, then closes
            except Exception:
                t.cancel()
        if self.pa:
            try:
                self.pa.terminate()
            except Exception:
                pass
        with self.lock:
            self.partial = None
        self.save()
        S.log(f"meeting ended: {len(self.lines)} lines, {len(self.shots)} screenshots")
        finish_saved(self.dir, opened=True, overlay=self)
        self.phase = "done"
        time.sleep(2)
        self.phase = "gone"
        self.app.meeting = None


def transcript_text(data):
    return "\n".join(f"[{clock(l['t'])}] {l['name']}: {l['text']}" for l in data["transcript"])


def make_notes(data):
    text = transcript_text(data)
    if len(text) > 300_000:                                   # very long: keep the start and the end
        text = text[:150_000] + "\n[...]\n" + text[-150_000:]
    if S.ACCOUNT.signed_in():
        return S.ACCOUNT.call("POST", "/api/ai/meeting-notes", {"transcript": text}, timeout=120)["notes"]
    key = S.load_keys().get("groq")
    if not key:
        return None
    payload = {"model": NOTES_MODEL, "temperature": 0, "reasoning_effort": "medium",
               "response_format": {"type": "json_object"},
               "messages": [{"role": "system", "content": NOTES_PROMPT}, {"role": "user", "content": text}]}
    req = urllib.request.Request("https://api.groq.com/openai/v1/chat/completions", data=json.dumps(payload).encode(),
                                 headers={"Authorization": f"Bearer {key}", "Content-Type": "application/json",
                                          "User-Agent": "sondar"})
    with urllib.request.urlopen(req, timeout=120) as r:
        return json.loads(json.load(r)["choices"][0]["message"]["content"])


def notes_md(data):
    n = data.get("notes") or {}
    out = [f"# {data.get('title') or 'Meeting'}", ""]
    started = datetime.datetime.fromisoformat(data["started_at"]).astimezone()
    out.append(f"{started:%d %b %Y, %H:%M}" + (f" · {data['app']}" if data.get("app") else "") + "\n")
    if n.get("summary"):
        out += ["## Summary", n["summary"], ""]
    if n.get("decisions"):
        out += ["## Decisions"] + [f"- {x}" for x in n["decisions"]] + [""]
    if n.get("actions"):
        out += ["## Action items"] + [f"- [ ] {a.get('text', '')}" + (f" ({a['owner']})" if a.get("owner") else "")
                                       for a in n["actions"]] + [""]
    if data.get("shots"):
        out += ["## Screenshots"] + [f"- [{clock(s['t'])}] ![](shots/{s['file']})" for s in data["shots"]] + [""]
    out += ["## Transcript", transcript_text(data)]
    return "\n".join(out) + "\n"


def upload(folder, data):
    S.ACCOUNT.call("PUT", f"/api/meetings/{data['id']}", {k: data[k] for k in
                   ("title", "app", "started_at", "ended_at", "transcript", "notes", "skipped")}, timeout=60)
    for s in data["shots"]:
        with open(os.path.join(folder, "shots", s["file"]), "rb") as f:
            S.ACCOUNT.call("PUT", f"/api/meetings/{data['id']}/shots/{s['id']}", raw=f.read(), timeout=60,
                           headers={"Content-Type": "image/jpeg", "X-Shot-At": str(s["t"])})


def finish_saved(folder, opened=False, overlay=None):
    """Notes, notes.md and the upload for a saved meeting. Also used at start-up for meetings that a crash or a
    restart cut short, so nothing said is ever lost."""
    path = os.path.join(folder, "meeting.json")
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if not data.get("ended_at"):
        last = data["transcript"][-1]["t"] if data["transcript"] else 0
        start = datetime.datetime.fromisoformat(data["started_at"])
        data["ended_at"] = (start + datetime.timedelta(milliseconds=last + 5000)).isoformat()
    if data["transcript"] and not data.get("notes"):
        try:
            data["notes"] = make_notes(data)
        except Exception as e:
            S.log(f"meeting notes: {e!r}")
    if data.get("notes") and not data.get("title"):
        data["title"] = (data["notes"].get("title") or "")[:120]
    if not data.get("title"):
        data["title"] = "Meeting " + datetime.datetime.fromisoformat(data["started_at"]).astimezone().strftime("%d %b, %H:%M")
    write_json(path, data)
    with open(os.path.join(folder, "notes.md"), "w", encoding="utf-8") as f:
        f.write(notes_md(data))
    data["finished"] = True             # notes made (or tried) and notes.md written
    write_json(path, data)
    if overlay:
        overlay.notes = data.get("notes")
    web = None
    if S.ACCOUNT.signed_in() and prefs()["save_meetings"] and data["transcript"]:
        try:
            upload(folder, data)
            data["synced"] = True
            write_json(path, data)
            web = f"{S.SERVER}/dashboard/meetings/{data['id']}"
        except Exception as e:
            S.log(f"meeting upload: {e!r}")
    if opened:
        if not data["transcript"]:
            S.log("meeting: nothing was heard")
        elif web:
            webbrowser.open(web)
        else:
            os.startfile(os.path.join(folder, "notes.md"))
    return data


def finish_leftovers():
    """At start-up: finish meetings a crash cut short, and upload ones that couldn't be uploaded then."""
    root = meetings_dir()
    if not os.path.isdir(root):
        return
    for name in sorted(os.listdir(root)):
        path = os.path.join(root, name, "meeting.json")
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
            # "finished", not "ended_at": quitting mid-meeting writes ended_at at once, then exits before
            # the notes are made, and such a meeting was never finished
            unfinished = not data.get("finished") and (
                not data.get("ended_at") or (data.get("transcript") and not data.get("notes")))
            if unfinished or (not data.get("synced") and S.ACCOUNT.signed_in()
                                            and prefs()["save_meetings"] and data.get("transcript")):
                finish_saved(os.path.join(root, name))
        except Exception as e:
            S.log(f"meeting leftover {name}: {e!r}")


def past_meetings():
    if S.ACCOUNT.signed_in():
        webbrowser.open(f"{S.SERVER}/dashboard/meetings")
    else:
        os.makedirs(meetings_dir(), exist_ok=True)
        os.startfile(meetings_dir())


# ---------------------------------------------------------------- preview (for design reviews)

def preview(path):
    """--meeting-preview out.png: the overlay in its two states, drawn on a sample slide."""
    scale = S.user32.GetDpiForSystem() / 96 if S else 1.25
    fonts = overlay_fonts(scale, 2)
    slide = Image.new("RGB", (1600, 900), (250, 250, 248))
    d = ImageDraw.Draw(slide)
    d.rectangle([0, 0, 1600, 120], fill=(20, 20, 20))
    d.text((80, 60), "Pune launch: Q1 plan", font=S.font(56, True), fill=(255, 255, 255), anchor="lm")
    for i, (label, v) in enumerate([("Configurator", 0.9), ("Pricing sheet", 0.55), ("WhatsApp share", 0.8)]):
        y = 260 + i * 170
        d.text((80, y), label, font=S.font(44), fill=(20, 20, 20), anchor="lm")
        d.rounded_rectangle([600, y - 22, 600 + 900 * v, y + 22], 12, fill=(217, 134, 26))
    states = [
        {"phase": "live", "now": 0.4, "elapsed_ms": 18 * 60_000 + 24_000, "sharing": True,
         "line": ("Speaker 2", "Also, is the WhatsApp share working now?", False),
         "suggestion": {"thumb": slide, "left": 0.62, "title": "New slide"}},
        {"phase": "live", "now": 0.9, "elapsed_ms": 18 * 60_000 + 31_000, "sharing": True,
         "line": ("You", "Yes, it was fixed on Monday, and the pricing", True), "toast": "Screenshot saved · 4 so far"},
    ]
    pics = [draw_overlay(st, fonts, scale)[0] for st in states]
    pics = [p.resize((p.width // 2, p.height // 2), Image.LANCZOS) for p in pics]
    bg = slide.resize((round(1180 * scale), round(664 * scale)))
    canvas = Image.new("RGB", (bg.width, bg.height + 20), (246, 245, 242))
    canvas.paste(bg, (0, 0))
    x = bg.width - pics[0].width - round(16 * scale)
    canvas.paste(pics[0], (x, round(16 * scale)), pics[0])
    canvas.paste(pics[1], (x, round(16 * scale) + pics[0].height + round(40 * scale)), pics[1])
    canvas.save(path)
    print(path)
