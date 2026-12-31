<p align="center"><img src="assets/logo.svg" width="124" alt="The Sondar logo"></p>

<h1 align="center">Sondar</h1>

<p align="center"><b>You talk. It types.</b><br>
Press two keys, talk, and clean text lands at your cursor.<br>
A free, open-source alternative to Wispr Flow for Windows, written in Rust.</p>

<p align="center"><a href="https://github.com/utkarshalpha/sondar/releases/latest/download/Sondar-setup.exe"><img src="assets/download.webp" width="320" alt="Download Sondar for Windows"></a><br>
8 MB · Windows 11 · no account · no word limit</p>

<p align="center"><a href="https://getsondar.github.io/"><img src="assets/film.webp" width="784" alt="A short film: an angry sentence, half Hindi and half English, turns into a calm mail in English. Say it angry. Send it polite."></a><br>
<b><a href="https://getsondar.github.io/">getsondar.github.io</a></b></p>

## How it works

| Keys | What happens |
|---|---|
| **Ctrl + Win** | Start talking. Press them again, and your words are cleaned up and pasted. |
| **Ctrl + Shift + Win** | The same, written in your style: Formal, Prompt, or one of your own. |
| **Esc** | Cancel. |

<p align="center"><img src="assets/you-talk.webp" width="880" alt="Three examples of what you say and what Sondar types. Regular: um so let's meet at five no wait six becomes So let's meet at six. Formal: an angry sentence in Hindi and English becomes a polite mail in English. Prompt: a long mumble about a slow checkout page becomes a clear task with context, what to do, what to leave alone and when it is done."></p>

- **English and Hinglish.** Mix Hindi and English as you like. It is always written in English letters: *kal subah milte hain*.
- **Your own style** is one sentence, such as "Short and friendly, no emojis, end with a question."
- **Nowhere to type?** Your words are copied to the clipboard instead.
- **Everything in small letters?** One switch in Settings.

While you talk, a small pill sits above the taskbar. Nothing else is on the screen, and it always says what is going on:

<p align="center"><img src="assets/pill.webp" width="880" alt="The pill in six moments. You talk: it shows your last words. You stop: clean text in about a second. It is there: Pasted, Formal. The internet is gone: it waits, then goes on. Nowhere to type: Copied to clipboard. Cancelled by mistake: Copy brings the words back."></p>

## What is better in 2.0

The last version, 1.0.3, was a Python app. This one is new from the ground up: one small program in Rust, with no browser inside.

<p align="center"><img src="assets/better.webp" width="880" alt="Version 1 in Python against version 2.0 in Rust. The file you download: 40 MB, now 8 MB. Memory while it waits: over 30 MB, now 6 MB. From your last word to the text: 3 seconds, now 1 second."></p>

| | Before (1.0.3) | Now (2.0) |
|---|---|---|
| **The internet drops** | Your words were lost | It waits, and you go on where you stopped |
| **The PC goes down** | Lost | Your voice is on the disk while you speak, and is written later |
| **Cancelled by mistake** | Lost | One click copies your words |
| **One dictation** | 20 minutes at most | One hour |
| **Languages** | English | English and Hinglish |
| **Misheard words** | Stayed wrong | Put right when the rest makes them clear: "S3 packet" becomes "S3 bucket" |
| **Styles** | None | Formal, Prompt and your own |
| **Names and brands** | No list | A dictionary, spelled your way |
| **Someone talks beside you** | In your text | Left out |
| **Your keys** | In a plain file | Locked to your Windows account |
| **The window** | Only settings | Home, History, Styles, Dictionary, Usage, Settings |
| **A new version** | Swap the file by hand | Setup does it. The old one stays until the new one is there |

Sondar takes **3 MB** of memory right after a start, **6 MB** while you talk and after a day of dictating, and **7 MB** for its window, only while it is open.

<sub>Measured on a Windows 11 laptop, December 2026. Memory is private memory, the number Sondar shows in its window. For version 1 it is only Python and its libraries, so the app itself needed more. The time runs from the second key press to the pasted text: the middle of 45 dictations with the Python app, and of 424 with this one.</sub>

## The window

It opens from the tray or the Start menu, only when you want it.

<p align="center"><img src="assets/window.webp" width="880" alt="The Home page of the Sondar window: the keys to press, the words of this week, the writing style and the last dictations"></p>

**History** keeps your last 200 dictations, on your PC only. **Usage** shows your Deepgram credit and how many free clean-ups are left today. In **Styles** you see what each one does, and add your own:

<p align="center"><img src="assets/styles.webp" width="880" alt="The Styles page: Formal and Prompt, each with an example of what you say and what Sondar writes, and a style of your own called LinkedIn"></p>

## Install

1. **Open [Sondar-setup.exe](https://github.com/utkarshalpha/sondar/releases/latest/download/Sondar-setup.exe).** It asks before it installs, and needs no administrator.
2. **Let it past the blue warning.** Windows may say "Windows protected your PC", because the file is not signed yet. Press **More info**, then **Run anyway**. The file's fingerprint (SHA-256) is on the [release page](https://github.com/utkarshalpha/sondar/releases/latest), and you can [build it yourself](#build-it-yourself).
3. **Paste your two keys.** Sondar shows you where to get them:
   - **[Deepgram](https://console.deepgram.com/signup)** turns your voice into text. A new account gets free credit. After that you pay Deepgram for the minutes you talk.
   - **[Groq](https://console.groq.com/keys)** cleans up the text and writes the styles. It is free up to a daily limit. Without it, your words are pasted as heard.

Made and tested on Windows 11 (64-bit). Windows 10 is not tested yet. To remove Sondar, open Windows Settings > Apps. It asks whether your files should go too.

## Privacy

Your voice goes straight from your PC to Deepgram, and the text to Groq, with your own keys. Sondar has no server, no account and no tracking. History, settings and keys stay on your PC. All of it, file by file: **[PRIVACY.md](PRIVACY.md)**.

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

## Coming from version 1?

Open the new setup. It takes over your settings, words, history, and your Deepgram and Groq keys. Not in the new one: meeting notes, Speechmatics, muting your music while you talk, and Alt + Shift + Z (History has a Copy button instead). Version 1 stays in [release 1.0.3](https://github.com/utkarshalpha/sondar/releases/tag/v1.0.3), its code in `sondar.py` and `meeting.py`.

## Contributing

Issues and pull requests are welcome. If Sondar saves you a subscription, a ⭐ helps others find it.

## Licence

[MIT](LICENSE) © 2026 Utkarsh Tiwari. The libraries inside Sondar and their licences are in [notices.txt](rust/assets/notices.txt), and in the app under Settings.

Sondar is an independent project and has nothing to do with Wispr. "Wispr Flow" is a trademark of its owner, named here only to say what Sondar is an alternative to.

<a href="https://slint.dev"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/MadeWithSlint-logo-dark.svg">
  <img src="assets/MadeWithSlint-logo-light.svg" height="40" alt="Made with Slint">
</picture></a>
