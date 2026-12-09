<p align="center"><img src="assets/icon.png" width="96" alt="Sondar icon"></p>

<h1 align="center">Sondar</h1>

<p align="center">Fast, accurate voice typing for Windows. Press a key, talk, press it again, and clean text lands where your cursor is.</p>

<p align="center">Open source · MIT license · Windows 10/11</p>

---

## How it works

| Key | What it does |
|---|---|
| **Ctrl + Win** | Start talking |
| **Ctrl + Win** again | Stop and paste the text at your cursor |
| **Esc** | Cancel |
| **Alt + Shift + Z** | Paste the last dictation again |

- While you talk, a small black pill with a live waveform sits above the taskbar, with your last few words in small text above it. Nothing is on screen otherwise.
- A soft tap sound plays when you start and stop. Music and videos are muted while you talk, then put back.
- If the cursor isn't in a text box when you finish, nothing is lost: the text is copied and a small card shows it with a **Copy** button for 5 seconds.
- Sondar starts with Windows and lives in the tray (right-click: Microphone, Settings, Quit).

## Speech engines

Bring your own key. Choose the engine in **Settings**:

- **[Deepgram](https://console.deepgram.com/)** (Nova-3): fast, good with names. Settings shows your credit left.
- **[Speechmatics](https://portal.speechmatics.com/)**: very accurate English with good punctuation. The free plan includes 20 hours of real-time transcription a month; Settings shows the minutes left.

Optional: a **[Groq](https://console.groq.com/)** key turns on AI polish. It removes "um"/"uh", keeps only the fix when you say "no wait, I mean…", and tidies grammar before pasting. Without it, the engine's text is pasted as is.

Keys are stored only on your PC, in `%USERPROFILE%\.sondar\keys.json`, and are shown masked (`abcd******xyz`) in Settings.

## Install

**Download:** grab `Sondar.exe` from the [latest release](../../releases/latest), run it, and paste your key in the Settings window that opens.

**From source** (Python 3.11+):

```powershell
git clone https://github.com/utkarshalpha/sondar
cd sondar
python -m pip install -r requirements.txt
pythonw sondar.py
```

**Build the .exe yourself:** `.\build.ps1` → `dist\Sondar.exe`

## Test without a microphone

```powershell
python sondar.py --test some.wav                  # 16 kHz mono 16-bit WAV, uses the engine from Settings
python sondar.py --test some.wav --engine deepgram
```

## Privacy

Audio goes straight from your PC to the speech engine you chose, and (if you added a Groq key) the text goes to Groq for cleanup. Sondar has no server of its own and collects nothing.

## License

[MIT](LICENSE) © 2026 Utkarsh Tiwari
