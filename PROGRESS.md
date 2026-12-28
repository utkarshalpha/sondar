# Sondar: road to production

Updated every chat. Last update: 2026-12-28.

```
Overall   [#######-------------]  35%
```

| # | Stage | Progress | State |
|---|-------|----------|-------|
| 1 | Python app fixes (RAM, slow start, Hinglish, audit) | `[##########]` 100% | done |
| 2 | Gen Z style (third mode) | `[##########]` 100% | done, commit 4a94901, not installed yet |
| 3 | Pick the new app stack | `[##########]` 100% | Rust + Win32, built on PC-47 in the background |
| 4 | Rust app, slice 1: hotkey -> mic -> Deepgram -> paste | `[########--]` 80% | built: 388 KB file, 1.4 MB memory; waiting for your test (Ctrl+Alt+Space) |
| 5 | Rust app, the rest: pill, tray, settings, modes, Hinglish, sign-in, meetings | `[----------]` 0% | after slice 1 is measured |
| 6 | Faster paste after you stop talking | `[----------]` 0% | pipeline change, works in Python and Rust |
| 7 | Logo + sign-in page + dashboard redesign | `[#---------]` 10% | logo tool installed; images first, you pick |
| 8 | Production launch (see checklist) | `[#---------]` 10% | needs your decisions |

## Where we are now (baseline, Python build 2ee7c7a)

```
exe size         40.7 MB
RAM (private)    about 59 MB idle
stop -> paste    about 2 s   (speech engine finish + Groq polish about 0.8-1 s)
```

Goal for the Rust app: exe under 10 MB, RAM under 20 MB idle, hotkey never missed when the PC is low on memory.
The wait after you stop is mostly network (Deepgram finishing + Groq), so stage 6 fixes it, not the language.

## Rust port: must keep these fixes (parity list)

- Stale Ctrl/Win pruning with GetAsyncKeyState; wait for keys up before paste, else show the card
- Clipboard save/restore with the format whitelist and 32 MB cap
- Warm Deepgram socket with KeepAlive + ping check, recycled after 240 s
- Reconnect limits (3 after a good connect, 1 if it never connected), never on quota/cancel
- Watchdog: one restart per 30 min, never mid-dictation, meetings only after 120 s frozen
- Speaker mute file recovery after a crash
- Same `~/.sondar` files and the same single-instance mutex
- Hinglish converter: tested against outputs saved from the Python `hinglish()`

## Production checklist

- [ ] Code signing certificate (stops the Windows "unknown app" warning) - your decision, costs money
- [ ] Installer (MSI or NSIS) with Start menu, startup and clean uninstall
- [ ] Auto-update (signed update files from GitHub Releases)
- [ ] Sign-in: Google + Microsoft OAuth apps on the live server
- [ ] Keys stored with Windows DPAPI, not plain text
- [ ] `.sondar` folder permissions cleaned (two extra accounts can edit it)
- [ ] Meeting upload off by default, or asked once
- [ ] Log rotation + "clear history" button
- [ ] Crash reports (opt-in)
- [ ] sondar-cloud: commit Live page, migrate, deploy; delete test Neon branch
- [ ] Release on GitHub - only when you say so

## Decisions waiting for you

1. Go ahead with the Rust app (stage 4)?
2. Close the two old chat windows (14 Dec, 15 Dec, about 3.4 GB) so builds have room?
3. Install the latest Python build now (Hinglish in English letters + Gen Z)?

## Log

- 2026-12-28: Rust slice 1 built on PC-47 (388 KB, 1.4 MB idle). Fixed Python build installed (no more Urdu). Progress board now in every chat with a Project map.
- 2026-12-28: Gen Z mode added and tested. Framework research done. LogoLoom (logo tool) installed in `Documents\Sondar Plans\logo-tools`.
- 2026-12-17: Hinglish in English letters, old logo back (17bb703).
