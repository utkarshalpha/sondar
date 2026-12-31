<p align="center"><img src="rust/assets/icon-256.png" width="96" alt="Sondar logo"></p>

<h1 align="center">Sondar</h1>

<p align="center"><b>Press Ctrl + Win and talk. Your words land wherever your cursor is.</b><br>
A free, open-source alternative to Wispr Flow for Windows. Written in Rust, it needs only 3 to 6 MB of memory.</p>

<p align="center">
  <a href="https://github.com/utkarshalpha/sondar/releases/latest/download/Sondar-setup.exe"><b>⬇ Download Sondar-setup.exe</b></a> (8 MB)<br>
  Windows 11 · No account · No word limits · MIT licence
</p>

<p align="center"><a href="https://utkarshalpha.github.io/sondar/"><img src="assets/film.webp" width="800" alt="From the Sondar film: angry words are spoken, a polite mail appears"></a><br>
<a href="https://utkarshalpha.github.io/sondar/">See the whole film with sound on the website</a></p>

<p align="center"><a href="https://slint.dev"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/MadeWithSlint-logo-dark.svg">
  <img src="assets/MadeWithSlint-logo-light.svg" height="40" alt="Made with Slint">
</picture></a></p>

## How it works

| Keys | What happens |
|---|---|
| **Ctrl + Win** | Start talking. Press them again: your words are cleaned up and pasted. |
| **Ctrl + Shift + Win** | The same, written in your style: Formal, Prompt, or one of your own. |
| **Esc** | Cancel. |

While you talk, a small pill above the taskbar shows your last words. Otherwise nothing is on the screen.

<p align="center"><img src="assets/window.png" width="800" alt="The Sondar window, and under it the small pill that shows your words while you talk"></p>

- **Clean text.** "Um", repeats and "no wait, I mean…" are gone, and mistakes are fixed. A misheard word is put right when the rest of what you said makes it clear. Prefer everything in small letters? One switch in Settings.
- **English or Hinglish.** Mix Hindi and English as you like. It is written in English letters: *kal subah milte hain*.
- **Formal** turns whatever you say, in whatever mood, into calm English for work. **Prompt** turns it into a clear task for AI tools. For your own style, say in a few words how it should sound.
- **Dictionary.** Add the names and brands that should be spelled your way.
- **The internet drops? Sondar tells you.** Two low taps, and it stops listening. What you said until then is kept, and when you are online again, you just go on. Your last 200 dictations are in History.
- **Only the main voice.** If someone else talks nearby, their words are left out. History still shows them.

## How light it is

Sondar is one small Windows program, with no browser inside.

| | Memory |
|---|---|
| Waiting for Ctrl + Win | **3 MB** after a start, **6 MB** after a day of dictating |
| While you talk | **6 MB** at most |
| Its window, only while it is open | **7 MB** |

*Private memory, the number Sondar shows in Settings. Task Manager shows even less. Version 2.0.0 on Windows 11, over 60 dictations of up to four minutes, 31 December 2026.*

## Install

1. Open **[Sondar-setup.exe](https://github.com/utkarshalpha/sondar/releases/latest/download/Sondar-setup.exe)**. It asks before it installs, and needs no administrator. Made and tested on Windows 11 (64-bit). Windows 10 is not tested yet.
2. Windows may say **"Windows protected your PC"**, because the file is not signed yet. Press **More info**, then **Run anyway**. The file's fingerprint (SHA-256) is on the [release page](https://github.com/utkarshalpha/sondar/releases/latest), and you can [build it yourself](#build-it-yourself).
3. Paste your own keys in Settings. Sondar shows you where to get them:
   - **[Deepgram](https://console.deepgram.com/signup)** turns your voice into text. It is needed. A new account gets free credit, after that you pay Deepgram for the minutes you talk.
   - **[Groq](https://console.groq.com/keys)** cleans up the text and writes the styles. It is free up to a daily limit. Without it, your words are pasted as heard.

To remove Sondar: Windows Settings > Apps > Sondar > Uninstall. It asks whether your files should go too.

## Privacy

Your voice goes straight from your PC to Deepgram, and the text to Groq, with your own keys. Sondar has no server, no account and no tracking. Your history, settings and keys stay on your PC, and the keys are locked to your Windows account. All of it, file by file: **[PRIVACY.md](PRIVACY.md)**.

## Next to Wispr Flow

| | **Sondar** | Wispr Flow |
|---|---|---|
| Price | **Free.** You only pay Deepgram, once its free credit is used up | Free with a weekly word limit, or Pro for $12 to $15 a month |
| Word limit | **None** | On the free plan |
| Source code | **Open** (MIT) | Closed |
| Runs on | Windows | Mac, Windows, Linux, iPhone, iPad, Android |

Wispr Flow does more. Sondar does the main thing well: talk, and clean text appears where you type. (Wispr's prices as on its website on 31 December 2026.)

## Build it yourself

With [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```powershell
git clone https://github.com/utkarshalpha/sondar
cd sondar\rust
cargo test -- --test-threads=1
cargo build --release
copy target\release\sondar.exe Sondar-setup.exe
```

A file with "setup" in its name installs Sondar when you open it.

## Version 1

The first Sondar was written in Python and also took meeting notes. Version 2 does not. You find version 1 in [release 1.0.3](https://github.com/utkarshalpha/sondar/releases/tag/v1.0.3), and its code in `sondar.py` and `meeting.py`. Version 2 takes over its settings, words, history, and Deepgram and Groq keys.

## Contributing

Issues and pull requests are welcome. If Sondar saves you a subscription, a ⭐ helps others find it.

## Licence

[MIT](LICENSE) © 2026 Utkarsh Tiwari. The libraries inside Sondar and their licences are in [notices.txt](rust/assets/notices.txt), and in the app under Settings.

Sondar is an independent project and has nothing to do with Wispr. "Wispr Flow" is a trademark of its owner, named here only to say what Sondar is an alternative to.
