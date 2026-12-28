<p align="center"><img src="assets/icon.png" width="96" alt="Sondar icon"></p>

<h1 align="center">Sondar</h1>

<p align="center"><b>A free, open-source Wispr Flow alternative for Windows.</b><br>Press Ctrl+Win, talk, press it again, and clean text lands wherever your cursor is.</p>

<p align="center">
  <a href="../../releases/latest"><b>⬇ Download Sondar.exe</b></a> ·
  Open source (MIT) · Windows 10/11 · No account · No word limits
</p>

---

## Why Sondar

| | **Sondar** | Wispr Flow |
|---|---|---|
| Price | **Free**, open source | Free up to 2,000 words/week; Pro $12–15/month |
| Word limit | **None.** You use your own speech key | 2,000 words/week on the free plan |
| Account | **Not needed** | Required |
| Source code | **Open (MIT)** | Closed |
| Where your voice goes | Straight to the speech engine you pick; Sondar has no server | Wispr's cloud |
| Speech engine | **Your choice:** Deepgram Nova-3 or Speechmatics | Wispr's own |
| AI cleanup (um/uh, "no wait, I mean…") | Optional, with a free Groq key | Built in |
| Platforms | Windows | Mac, Windows, iPhone |

Wispr Flow does more (per-app tone, snippets, team features, mobile). Sondar does the core well: talk, and clean text appears where you type, for free.

**Cost in practice:** Speechmatics' free plan includes 20 hours of real-time transcription every month, which is more than most people dictate. Deepgram is pay-as-you-go and gives new accounts free credit.

## How it works

| Key | What it does |
|---|---|
| **Ctrl + Win** | Start talking |
| **Ctrl + Win** again | Stop and paste the text at your cursor |
| **Ctrl + Shift + Win** | Same, but rewritten in your mode first (Formal, Prompt or Gen Z) |
| **Esc** | Cancel |
| **Alt + Shift + Z** | Paste the last dictation again |

- While you talk, a small black pill with a live waveform sits above the taskbar, with your last few words in small text above it. Nothing is on screen otherwise.
- A soft tap sound plays when you start and stop. Music and videos are muted while you talk, then put back.
- If the cursor isn't in a text box when you finish, nothing is lost: the text is copied and a small card shows it with a **Copy** button for 5 seconds.
- Sondar starts with Windows and lives in the tray (right-click: Modes, Microphone, Settings, Quit).

## Modes (Ctrl + Shift + Win)

Pick a mode from the tray icon: right-click → **Modes**. Then hold Shift with Ctrl+Win, and Sondar rewrites what you said before pasting it. Plain Ctrl+Win stays as it is.

| Mode | For | You say | It pastes |
|---|---|---|---|
| **Formal** (default) | Office messages, meetings, email | "send me these files on monday" | "Please send me these files on Monday." |
| **Prompt** | AI coding tools (Claude Code, Cursor, Copilot) | "add dark mode to settings dot tsx, remember it in local storage, don't touch the header" | A goal line, then **Requirements:** and **Don't:** bullets, with `settings.tsx` spelled right |

- Shift counts on either press: start with Ctrl+Win and stop with Ctrl+Shift+Win, or the other way round.
- While recording, the pill shows the mode's name (orange **Formal**, blue **Prompt**, pink **Gen Z**) before your words.
- Modes need a Groq key. If it is missing or Groq can't be reached, your words are pasted as spoken and a short note says why. Nothing is lost.
- It only rewrites. It never answers or acts on what you said, even if you dictate a question or a command.

## Hindi + English

In **Settings → Language you speak**, pick **Hindi + English (mixed)**. Then speak Hindi, English or both in one sentence, and Sondar always pastes English: *"yaar login page pe button ka color blue kar do"* becomes *"Change the button color on the login page to blue."* It works with plain Ctrl+Win and with both modes.

- Each engine makes different mistakes with Hindi (one drops a "नहीं", another hears "cash" for cache), so the same audio goes to every engine you have a key for: Deepgram and Speechmatics live, and Groq's Whisper when you stop. Groq compares the versions, keeps what most of them heard, then writes it in English. If one engine fails, the others carry on.
- Turning it into English needs the Groq key. Without one, the words are pasted as heard and a note says why.
- While recording, the pill shows a green **HI+EN** label.

## Only my voice

On by default (tray menu: **Only my voice**). If someone nearby talks while you dictate, their words are left out. A voice is left out only when the speech engine hears it as a different speaker *and* it is clearly quieter than you (less than half as loud). Left-out words are saved in **Recent dictations**, so nothing is lost. Someone talking as close to the mic as you are can't be told apart this way.

## Meeting notes (Alt + Shift + M)

Press **Alt + Shift + M** when a meeting starts (or use **Meeting notes** in the tray menu). Press it again, or **End** on the overlay, when it's over.

- **Everything said is written down**: you from the microphone, everyone else from the speakers, so it works with Google Meet, Zoom, Teams or any call app. Without headphones, lines that repeat what others just said are left out.
- **Screenshots are offered, never forced.** When you share your screen and a new slide settles, a small card asks *Save a screenshot?* Press **Take**, **Skip**, or ignore it (it goes away after 12 seconds). **Alt + Shift + S** or the camera button takes one any time. *Offer screenshots* in the tray menu: when I share my screen (default), whenever slides change in a meeting, or never.
- **Hidden from screen share.** The overlay in the top-right corner is excluded from screen capture and recordings (Windows 10 2004 or newer), and clicking it never takes focus from the meeting. Drag it to move it.
- **Nothing is lost.** The transcript is saved every few seconds in `%USERPROFILE%\.sondar\meetings`. A meeting cut short by a crash is finished the next time Sondar starts.
- **Notes when you end:** summary, decisions, action items and topics, in `notes.md` next to the transcript and screenshots. Signed in, the meeting is also saved to your Sondar account and opens on the website (turn that off on the website's Meetings page). Your meetings are private to you, even from your company's admins.

Needs a Sondar account, or your own Deepgram key (and a Groq key for the notes). Tell people you're taking notes.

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
python sondar.py --test some.wav --mode formal      # also print the Formal rewrite
python sondar.py --test some.wav --speak mixed      # Hindi + English, written in English
python sondar.py --rewrite prompt "add dark mode to the settings page"   # try a mode on typed text
```

## Privacy

Audio goes straight from your PC to the speech engine you chose, and (if you added a Groq key) the text goes to Groq for cleanup and modes. Sondar has no server of its own and collects nothing.

## Contributing

Issues and pull requests are welcome. If Sondar saves you a subscription, a ⭐ helps other people find it.

## License

[MIT](LICENSE) © 2026 Utkarsh Tiwari

Sondar is an independent project and is not affiliated with or endorsed by Wispr. "Wispr Flow" is a trademark of its owner, used here only to describe what Sondar is an alternative to.
