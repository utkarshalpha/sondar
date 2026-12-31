# Sondar: road to production

Updated every chat. Last update: 2026-12-31.

Sondar 2.0 is the native Windows app, written in Rust. The release page still has the old Python app (1.0.3).

One phase at a time: build it, show it, get the yes. Only then the next one. Everything is tested together, once, before the release.

| # | Phase | State |
|---|-------|-------|
| 0 | The engine: shortcut, live words, clean-up, paste, never lose a word, first words sooner | done |
| 1 | The pill: same room at both ends, short messages, waits when the internet drops | done |
| 2 | The window: Home, where everything fits, and History, which can be deleted and says what happened | done |
| 3 | The window: Styles, where deleting asks first, and Dictionary, where a long list can be scrolled and Undo brings a word back | done |
| 4 | The window: Settings, where the language can be picked, and Usage | done |
| 5 | Setup that asks first, and removes itself cleanly | done |
| 6 | README, privacy policy, licence notices | done |
| 7 | Full test: 87 of 87 passed | done |
| 8 | Film, then release 2.0 | waits for a yes |

## Before the release

- [x] Keys locked with Windows' own protection (DPAPI), not plain text
- [x] Runs on a PC without Visual C++ installed
- [x] Log is capped, and never holds your words
- [x] Deepgram is told not to keep the audio for training
- [x] Setup asks first; uninstall leaves nothing behind
- [x] Language can be chosen, history can be cleared, start with Windows can be switched off
- [x] Notices for every library inside, in the app and in the repository
- [ ] "Made with Slint" beside the download link (comes with the new README, together with the release)
- [x] Privacy policy, linked in setup and in Settings
- [ ] Code signing: SignPath Foundation, free for open source. They sign projects that have already released, so 2.0 goes out unsigned first

Not in 2.0: sign-in, meeting notes, automatic updates.

## Log

- 2026-12-28: Rust slice 1 built (388 KB, 1.4 MB idle). Fixed Python build installed (no more Urdu). Progress board now in every chat with a Project map.
- 2026-12-28: Gen Z mode added and tested. Framework research done. LogoLoom (logo tool) installed in `Documents\Sondar Plans\logo-tools`.
- 2026-12-17: Hinglish in English letters, old logo back (17bb703).

## 2026-12-29

```
background app   about 2.4 MB private memory (pill included)
dashboard        about 8.4 MB while open, 0 when closed (own process)
exe              about 7.3 MB
```

- Never lose words: the whole recording is kept; if the live link breaks it is sent again in one go; offline it is saved in ~/.sondar/unsent recordings with Retry on the pill.
- The text stays on the clipboard after pasting. Nowhere to paste (desktop, taskbar): a card with the text and Copy.
- Pill: small, black and white, live words, voice bars, every error state. `sondar-native --pill-demo` plays them all.
- Glass: Windows' own Acrylic (the older trick drew black on new Windows), stays when unfocused; Clear / Light / Balanced / Frosted.
- Dictionary words go to Deepgram (English) and to the clean-up prompt.
- Logo: black circle with four white voice bars.

## 2026-12-29 (later)
- Home page scrolls instead of cropping; the window can't be made smaller than 940 x 620.
- "This week" chart shows the words on each bar; the old "Clean · always on" strip is now a Shortcuts card (Ctrl+Win clean, Ctrl+Shift+Win with a Formal / Prompt / Gen Z switch, Esc cancel).
- Setup moved to Settings. Dictionary hint uses neutral examples.
- Pill: no timer, sits higher, its glass follows the Settings > Look choice.
- Six new logo options drawn for the user to pick (Documents/Sondar Plans/logo options).

## 2026-12-29 (evening)
- Keys: Settings now opens with a Keys card. People paste their own Deepgram key (needed) and Groq key (optional), each with a "Get a free key" button. A key is tried against the provider before it is saved, and a wrong key says so.
- Keys are locked to this Windows account with DPAPI and stored as "dpapi:..." in ~/.sondar/keys.json; old plain keys are locked the first time they are read. Keys are shown masked, and the clipboard is cleared if it still holds the key.
- First run with no Deepgram key opens the dashboard on Settings; the pill says "Add your Deepgram key to start."
- Start, stop, cancel and error sounds, made by the app itself (no sound files).
- Pill colours now match the dashboard (blue accent, same glass and ink).
- Live text no longer freezes when Deepgram drops the link mid-dictation: the app reconnects and resends only the audio after the last finished words.
- New logo: "Voice cut" (option A), a rounded square split by a voice wave, in the app blue #2F6BF0, drawn sharp at every icon size. Checked with a Google image search: the plain cut S was already used by Zof AI, SEEB and InLight, the wave version had no match.
- Clean-up review of every dashboard screen: removed the avatar and month stats from the side menu (there is no sign-in), the greeting and repeated "Last" line on Home, repeated "Esc cancels", the badges on keys, the slogan banner on Invite and the extra card title on Dictionary. History is plain rows instead of a card per entry. The Clean style no longer looks selected. The selected menu item no longer turns bold, so the text stays still. Save and Add are only blue once there is something to save.

## 2026-12-29 (night)
- No start sound. Stop and cancel are one soft, short tap; error is two low taps. Previews in Documents/Sondar Plans/sounds.
- The pill shows only your last 5 words while you talk, and never grows wider than 190 px.
- The dashboard opens at 960 x 640 instead of 1100 x 720. The Start menu "Sondar" entry opened the old Python app's settings window; it now opens the new app.
- Styles: Clean card says "Ctrl + Win" instead of "Always on". Prompt style follows the current Opus 5.6 prompting guide (goal and reason first, natural sentences, asks for the agent's plan first when the speaker is unsure). Gen Z uses today's slang and keeps Hinglish as spoken. New Custom style: describe how it should sound, save, and Ctrl + Shift + Win writes that way.
- Invite a friend page removed; a "Share Sondar" row with Copy link sits at the end of Settings. Dictionary says what it is for.
- Logo is now "Wave": one blue voice wave, no box. A bolder line is drawn for the 16 to 24 px tray sizes.

## 2026-12-29 (late night)
- Home leads with what Sondar is for: the banner shows "You say" next to "Sondar writes" (clean-up is always on). It also shows how much memory the background app is using, read live from Windows.
- Styles: the Clean card is gone (it was never a choice). Formal, Prompt, Gen Z and Custom sit in two rows.
- The side menu ends with "Free and open source / Made by Utkarsh Tiwari" and a Star on GitHub link.
- The dashboard opens at 900 x 620.
- When there is nowhere to paste, Sondar no longer shows a big card. A small row says "Copied. Press Ctrl + V to paste.", a blue ring round its X counts down, and it closes after 6 seconds. The words are in History too.
- Logo is now the zigzag mark (studio set 04), exactly as drawn, in the app blue #2F6BF0, with no box.

## 2026-12-29 (early morning)
- Styles page is one even list: Formal, Prompt, Gen Z, then your own styles. Each row shows who it is for and a "You say / Sondar writes" example.
- "Custom" is gone. You create your own styles like profiles: a name and how it should sound. Each one then shows by its name on Styles, in the Home banner and in the pill. You can edit or delete it, and keep up to 6. An old custom text moves over as "My style".
- Home rebuilt: the banner holds the three shortcuts and a "Running · N MB" chip; "This week" sits next to a "Writing style" card with a Change style button.
- Formal is office mode: always English (Hindi is translated), anger and swearing become calm, courteous requests, nothing is invented, no blame or threats.
- Prompt: short requests stay short; long ones are sorted into Context / What to do / Leave alone / Done when / Questions, with a request for the agent's plan first. It never adds a reason or a check you did not say, and it asks for polish on design work.
- Gen Z: lowercase, no full stop, one or two short forms or slang words, no dated words, Hinglish kept as spoken, no slang or emoji when the message is serious.
- Clean (Ctrl + Win) still keeps the language you spoke.
- The Groq key is described as needed, not optional.
- Settings that start with a BOM (saved from Notepad) are read correctly.
- Found: Groq's free plan allows 100 requests a day on the main model; after that Sondar uses the smaller one.

## 2026-12-29 (afternoon)
- Tried a new pill (resting bar, hover hint, border countdown, connection-lost tap, auto-send, crash recovery, backup speech). The user did not like it: all of it was taken back out. Pill, internet handling and sounds are as in ecdf55e.
- Kept: Settings > Usage shows words this week, Groq clean-ups left today, and the real Deepgram balance. Clean-up on/off switch in Settings.
- Speech is Deepgram only, no backup service.
- Lesson: keep it simple, one thing at a time; never reinstall while the user is recording (check the log first).
- Pill is now solid black in light and dark (no glass), Sondar blue only in the wave. No green dot on Pasted, no yellow text. Copied shows just "Copied" and an X (no ring, no Ctrl V text). Problem messages are one short line; only a saved recording keeps a Retry button.
- The style shows as a small grey word on Writing and Pasted when Ctrl + Shift + Win was used, at the start or at the end.
- The pill fades out whole (it used to shrink to a thin sliver first).
- Paste: Sondar remembers the window you were typing in; if the Win key left the focus on the taskbar, it goes back there before pasting. The log says which window it saw.
- History: long dictations show 3 lines with "Show all". Usage has its own tab.
- The pill shows the moment Ctrl + Win is pressed (before the mic opens), comes in over ~50 ms and leaves over ~80 ms; "Pasted" leaves after 1.1 s.
- Settings has an About card (version, MIT licence, Made by with a GitHub link, Report it, Copy link). The sidebar keeps only Star on GitHub and the version.
- Your words now show in a fixed-width caption above the pill (last two lines, never shifts sideways); the pill keeps the wave, "Listening" and the style word in Sondar blue on the right. Fixes the flicker (the old in-pill text was trimmed and re-centred on every word). The first frame no longer shows the previous pill.
- Flicker fixed at the root: the fade step treated "fully shown" as not done and blinked 1.0 -> 0.8 -> 1.0 every other frame. Now it holds still (measured: same darkness on 130 of 130 frames).
- Live words: the whole sentence is sent (it used to be the last 5 words, which shifted on every word). The caption is a small subtitle (small type, 290 px), scrolls a whole line at a time and never shrinks back while you talk.
- No caption box: your words show inside the pill again, in a fixed-width window that glides left smoothly; the newest word is never cut off; a new sentence starts in place. No "Listening" word (just the wave until you speak).
- Pill text: Segoe UI Semibold 13.5, grid-fitted anti-alias (crisper); pill 34 px tall.
- Paste: the target is the window in front at the moment you finish (not when you started). If letting go of Win moved focus to Start or the taskbar, focus goes back to it (AttachThreadInput + SetForegroundWindow). Finished on the desktop: the card, focus never pulled anywhere.
- Pill: Segoe UI 13 (the Windows font), 32 px tall, word window about 5 words (165 px), new words shown at once. Only the last 16 words go to the pill, so long dictations no longer make it lag behind.
- Other voices: Deepgram tells speakers apart (diarize); when one voice clearly leads (60%+ of words, 8+ words) the others are left out. Tested: a second, quieter voice saying another sentence was removed, all 29 of the main words kept.
- Gen Z fixed: on the backup model it thought until it ran out of room and answered nothing, so plain clean-up came out. Now the backup model thinks briefly, answers are capped at 3000 tokens, and an empty answer is retried. Gen Z now always writes English like Formal and Prompt; plain Ctrl + Win keeps the language you spoke.
- No false "Pasted": before pasting, Sondar asks Windows whether a text box has focus (caret, terminal, or UI Automation edit field). If not, the card says "Copied · no text box in focus", with a ring round the X that empties over its 6 seconds.
- Esc cancel keeps what was heard (3+ words) in History; a 3 min 46 s dictation had been lost to Esc in another app.
- Pill: bars move about twice as much with your voice, each at its own speed; the pill snaps in over ~30 ms.
- Settings > Show words in the pill (on by default). Off: only the bars while speaking.
- Start delay: Deepgram (US) is ~0.3 s each way. A kept-ready connection was tried and dropped: Deepgram closes idle ones within 5-10 s. Sondar now only looks the server up every 30 s while the PC is in use, so a press never waits on that (up to 0.5 s).
- Internet drop: any break in the live link now sends the whole recording again at the end (a 60 s dictation had kept only its first 25 s). Recordings kept while offline go out by themselves within 20 s of the internet coming back, never while you speak, and land on the clipboard and in History.
- Gen Z style removed (Formal and Prompt stay; anyone on Gen Z falls back to Formal). Log capped at about 1 MB. Opening the live link waits at most 5 s to reach Deepgram and 8 s for the handshake.

## 2026-12-30 (night)
- Pill bars adapt to the microphone's loudness: quiet voices move them as much as loud ones.
- Pill redrawn from scratch. The blank space on the right came from the old drawing library, which said the text was wider than it drew it (20 px too much on a long line). Text is now measured by its real pixels: 14 px of room at both ends in every state, checked by a test at seven screen sizes.
- Pill: the bars stay (grey) while Sondar writes, the style is a blue word beside the text, longer messages have an X with a ring that empties, and resting the mouse on the pill stops the countdown.
- All pill messages rewritten in one place (messages.rs): what happened, then what to do, with a button where there is something to press (Open Settings, Allow, Copy).
- Setup: the release file installs itself only when it is called "Setup"; a build of your own just runs.
- The program carries its own C runtime, so it starts on a PC without Visual C++ installed.
- settings.json and keys.json are written so that they are always whole; a damaged settings file is put aside, not overwritten. The log could crash the app when it was cut inside a Hindi letter: fixed.
- Pill has no shadow any more: on a light window it was a grey strip under the pill, and its see-through pixels caught clicks meant for the app below. A thin light edge keeps the pill visible on dark windows.
- "Never lose a word" rebuilt. Your voice is written to disk while you speak, and the link to Deepgram only reads from that file, so a late start, a dropped connection and a crash are all the same case: go on from the last word that is sure. Words count as complete only when Deepgram has confirmed every second of the recording; otherwise the whole recording is sent again.
- A recording that cannot go out now (no internet, refused key, used-up credit) is kept and goes out by itself, also after Sondar or the PC was closed in the middle of it. It waits in the pill with a Copy button and never takes over the clipboard.
- One recording can follow the next at once: each is written in order on its own thread, and a late word never shows up in the next pill.
- Pasting: your words stay out of the Windows clipboard history and are not sent to your other devices; a window running as administrator is recognised and says so; after a long wait nothing is pasted into another window than the one you finished in.
- Clean-up that drops or adds a lot is not used: then the words are pasted as spoken, and the pill says why.
- Deepgram is told with every request not to keep the audio for training (mip_opt_out).
- Tested with 13 cases at once: normal, in a style, silence of 35 s, two voices, link cut, internet back late, no internet, wrong Deepgram key, wrong Groq key, no key, no microphone, microphone pulled out, closed in the middle. Nothing was lost in any of them.
- Shortcut rewritten. Ctrl + Win counts only when no other key comes with it, so Windows' own shortcuts (Ctrl + Win + an arrow, D, F4) no longer switch the microphone on. Shift counts at any moment of either press. Esc is Sondar's only while it records, and only alone: Ctrl + Shift + Esc still opens Task Manager.
- Locking the PC or putting it to sleep ends the recording. The words wait in the pill, with a Copy button, until you are back. The screen stays on while you speak.
- Tray icon and its menu are sharp at every screen scaling, and the icon comes back when Windows starts slowly or its taskbar restarts.
- First words sooner. Deepgram's American and European servers are both tried and the nearer one is used (same key, price and options; 0 of 314 test words differed). While you are dictating often, one line is kept ready, so a press needs no waiting. The first answer from Deepgram comes only when its clock reaches a full second, so a short silence is sent ahead to make that moment meet your first word.
  Measured on nine real recordings, old and new at the same time: first words 1.75 s -> 0.74 s after the voice begins, words complete 336 -> 221 ms after you stop.
- A line that never answers no longer holds anything up: another one is tried beside it after 0.7 s, then more, and the first to answer is taken. After a break Sondar goes back to the nearer server, which catches up at once.
- A clean-up model that has reached its free limit is not asked again until the limit is over, so the paste comes sooner.
- Pill: the last letter of long lines was cut in half ("can" read as "car"). Letters are now measured on the same kind of surface they are drawn on; a new check draws six long lines at seven screen scales and compares.
- 25 automatic checks and 23 break-it cases pass on the installed build.

## 2026-12-31
- When the internet drops while you speak: two low taps, the microphone pauses, and the pill stays open with "No internet waiting". When it is back the pill says "Reconnected" for a second, the microphone is on again, and you go on in the same recording. Before, it said "still recording" in small letters and you went on talking.
- One broken connection is no reason to stop: the next try comes at once, and only when that finds no internet does the recording pause. Starting without internet works the same way.
- What you said before the taps is kept, and written together with the rest. If you finish while it waits, the pill stays open and pastes by itself. Esc while you speak cancels; the X after you have finished only closes the pill, and the recording goes out later.
- After five minutes without internet the microphone does not come on again by itself. What you had said waits in the pill, with Copy.
- The pill says less: "Pasted" without a word count, "Copied to clipboard", "Cancelled" with Copy, and nothing at all when you said nothing.
- Tested with 11 internet cases: normal, cut in the middle, a short drop, cut twice, gone from the start, finished or cancelled while it waits, the pill closed while it waits, gone for more than five minutes. No word was lost in any of them.
- The project's own 28 checks (`cargo test`) run one after the other now: some of them share a folder, and side by side they got in each other's way.

## 2026-12-31 (later)
- The window is new inside: its own frame with Windows' glass, still without a browser engine, and only what has changed is drawn again.
- Home looks as before, and everything fits: the list at the bottom is no longer cut off.
- History can be deleted, after a question: the list and the recordings Sondar has kept. What still waits for the internet stays.
- History says when a dictation was cancelled, when it was written later, and when another voice was left out. A bar shows how far down the list you are, and new dictations come in without moving what you are reading.
- Words are counted per day on their own now, so the week is right with more than 200 dictations too.
- When another program holds the history file, nothing is lost: the words go in with the next dictation.
- The window works with the keyboard alone: Tab, arrow keys, Enter, Space and Esc.
- 38 checks. The new ones press keys in a window that is drawn in memory only.
- Styles and Dictionary look as before. New: deleting a style asks first, and writing one has the page to itself. A long word list can be scrolled (before, its end was out of reach), Undo brings a removed word back, a word that is already there is said, and several words can be added at once with commas.
- Correcting a style does not switch you to it any more. The examples are in English when Sondar is set to English, and without a Groq key the page says that styles need one.
- What a style is for is written in one place now, so Home and Styles always say the same.
- Every divider is equally thin, at every screen size.
- Settings and Usage look as before. New: the language can be picked, "Only the main voice" and "Start with Windows" have a switch, a saved key takes one line and Replace opens the box. Settings says where your words go and how much memory Sondar uses; Usage says how long you spoke this month.
- Two languages: English and Hinglish. The third one, which wrote Hindi as English, is gone, because the styles do that. Whoever had it gets Hinglish.
- Setup has a window now and asks before it installs, updates or removes. The Sondar that is there stays as it is until the new one has arrived whole. Removing keeps your settings, keys and history unless you choose to delete them.

## 2026-12-31 (night): the full test
- 87 of 87 passed on the finished file: 40 of the project's own checks, 19 for installing, updating and removing, 14 for the window, 14 for talking (internet gone, Esc, PC locked, microphone pulled out, two at once). The talking tests passed on Deepgram's European and American servers.
- Found and fixed on the way:
  - A dictation could be written a second time when its last recording was open in a player.
  - Dictionary words did not reach the speech engine in Hinglish. They do now. That helps with names, but it is not a guarantee: the engine itself hears the same clip differently from time to time.
  - A Dictionary with many long names would have stopped every dictation, because the speech engine refuses too many words. Now never more go along than it takes.
  - Opening setup and pressing Cancel locked the keys of version 1, so that version 1 could not read them any more.
  - Right after a start, the window said for two seconds that Sondar is off.
- Memory, private: 3 MB after a start, 4 to 6 MB over 60 real dictations, 7 MB for the window while it is open.
- Not tested yet: Windows 10, other real screens (only drawn at 100 to 200 %), a full disk, a PC that really goes to sleep while you talk.

## 2026-12-31 (noon): words that fit
- The clean-up (Ctrl + Win) first works out what you are talking about, and then puts a misheard word right when one that sounds like it fits: talking about storage, "S3 packet" becomes "S3 bucket". In English and in Hinglish.
- What it cannot tell stays as heard: names, numbers, and words that are too far off. Names that only you know belong in the Dictionary.
- Three free models instead of two. When the strongest one has reached its limit for the day, a second one takes over, then the small one: about 300 clean-ups a day instead of 200.
- When Groq takes a model away, the next one is asked. Before, that would have ended every clean-up.

## 2026-12-31 (afternoon): English stays English
- When you set Hinglish and speak a whole sentence in English, one word is sometimes heard as Hindi. If it breaks the sentence, the clean-up now writes the English word that sounds like it: "the ham page" becomes "the home page", "bhaee the way" becomes "by the way". Small words you mean, like yaar, bhai and theek hai, stay.
- New switch in Settings: Only small letters. Names and first words are written small too, in every style.
- The window is clear from the start, so what is behind it shows through. Settings still has Light, Balanced and Frosted.
- Checked: 41 automatic checks, the new switch pressed in the finished file and still on after a restart, two spoken sentences through the finished file.
