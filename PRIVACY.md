# Privacy

*Sondar 2, 31 December 2026*

**Sondar has no server, no account and no tracking. The people who make Sondar get nothing from you: not your voice, not your words, not even that you use it.**

## What leaves your PC

| What | Where to | When |
|---|---|---|
| Your voice | [Deepgram](https://deepgram.com/privacy), which turns it into text | From Ctrl + Win until you press it again or cancel. A recording made without internet goes out once you are online again. |
| The text of it | [Groq](https://groq.com/privacy-policy), which cleans it up or writes your style | After you stop. Only if you saved a Groq key, and only if the clean-up is on or you use a style. |
| Words from your Dictionary, and the rules of your own style | Deepgram (the words) and Groq (both) | Together with the voice and the text, so that names are spelled right. |
| Your Deepgram or Groq key | The service it belongs to, and nobody else | With each request, and when you save it, to see whether it works. |

- Every request tells Deepgram **not to use your voice to train its models**.
- You use Deepgram and Groq with your own accounts, so their rules apply to what they receive.
- So that you do not have to wait, Sondar looks now and then which Deepgram server is nearer, and keeps a connection ready for 20 minutes after you dictate. No voice and no words go through it before you press Ctrl + Win.
- When you open Usage, Sondar asks Deepgram how much credit you have left.
- Sondar does not look for updates, and sends no reports of mistakes and no statistics.

The microphone is on only while you dictate.

## What stays on your PC

Everything is in one folder, `.sondar` in your user folder:

| File | What is in it |
|---|---|
| `recent dictations.txt` | Your last 200 dictations: the text, your own words if a style changed them, and words of other voices that were left out. Cancelled ones are there too, so that you can still copy them. |
| `last recording.wav` | The sound of your last dictation. The next one replaces it. |
| `unsent recordings` | Sound that could not be sent yet. It goes out by itself, and is then gone. A recording without words, or one that Deepgram did not take, is kept for 30 days. |
| `usage.json`, `groq-usage.json` | Numbers only: minutes per month, words per day, and how many free clean-ups are left today. |
| `settings.json` | Your settings, your Dictionary and your own styles. |
| `keys.json` | Your keys, locked by Windows so that only your Windows account can read them. |
| `native-log.txt` | Notes for finding faults, such as "connected in 240 ms". Never your words. It stays below about 1 MB. |

**The clipboard.** Sondar pastes through the clipboard, and your words stay there so that you can paste them again. It asks Windows to leave them out of the clipboard history (Windows + V) and not to send them to your other devices.

## How to delete it

- **History > Delete history** deletes the list and the sound. Only recordings that still wait for the internet stay, until they are sent.
- **Windows Settings > Apps > Sondar > Uninstall** removes the program, and asks whether all of your files should go too.
- For what Deepgram or Groq have received, ask them. It is your own account with them.

## Questions

Ask in the [issues](https://github.com/utkarshalpha/sondar/issues). The whole code is open, so you can check every line of this page.
