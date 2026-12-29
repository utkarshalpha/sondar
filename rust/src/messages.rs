//! Everything Sondar tells you in the pill, in one place: what happened, then what to do about it.
//! Short, plain, true. If a message names a reason, the code that shows it has checked that reason.
use crate::pill::{say, Act, Msg};
use crate::polish;

pub fn pasted(words: usize, style: Option<String>) -> Msg {
    say("Pasted", &format!("{words} word{}", if words == 1 { "" } else { "s" })).style(style)
}

/// Your words were pasted, but the clean-up (or the style you asked for) did not happen. `why` is polish::WHY.
pub fn pasted_as_spoken(why: u8) -> Msg {
    let m = |more: &str| say("Pasted", more).stay(5.0);
    match why {
        polish::KEY => m("as spoken, Groq key refused").button("Open Settings", Act::OpenSettings),
        polish::LIMIT => m("as spoken, clean-up limit reached"),
        _ => m("as spoken, clean-up didn't answer"),
    }
}

/// No text box to type into: your words are on the clipboard.
pub fn copied() -> Msg {
    say("Copied", "paste it anywhere").stay(6.0)
}

pub fn copy_failed() -> Msg {
    say("Couldn't copy", "your words are in History").problem().button("Open", Act::OpenSettings).stay(8.0)
}

pub fn nothing_heard(silent_mic: bool) -> Msg {
    match silent_mic {
        true => say("Nothing heard", "is the microphone on?").button("Check", Act::SoundSettings).stay(6.0),
        false => say("Nothing heard", "speak a little closer").stay(4.0),
    }
}

/// `kept`: enough was said to be worth keeping, so it is in History.
pub fn cancelled(kept: bool) -> Msg {
    match kept {
        true => say("Cancelled", "kept in History").stay(3.0),
        false => say("Cancelled", ""),
    }
}

pub fn no_key() -> Msg {
    say("Add your Deepgram key to start", "").button("Open Settings", Act::OpenSettings).stay(8.0)
}

pub fn no_microphone() -> Msg {
    say("No microphone found", "").problem().button("Sound settings", Act::SoundSettings).stay(8.0)
}

pub fn microphone_blocked() -> Msg {
    say("Windows is blocking the microphone", "").problem().button("Allow", Act::MicSettings).stay(8.0)
}

pub fn microphone_busy() -> Msg {
    say("Another app is using the microphone", "").problem().stay(6.0)
}

/// These three keep the recording and send it later by themselves.
pub fn no_internet() -> Msg {
    say("No internet", "recording saved, sends by itself").problem().stay(8.0)
}

pub fn key_refused() -> Msg {
    say("Deepgram key refused", "recording saved").problem().button("Open Settings", Act::OpenSettings).stay(8.0)
}

pub fn credit_used_up() -> Msg {
    say("Deepgram credit used up", "recording saved").problem().button("Open Settings", Act::OpenSettings).stay(8.0)
}

/// A recording kept while offline has been written. It never takes over your clipboard: Copy is yours to press.
pub fn saved_recording_ready(text: String) -> Msg {
    say("Your saved recording is ready", "").button("Copy", Act::Copy(text)).stay(12.0)
}

/// All of them, for the pictures and the tests.
pub fn all() -> Vec<Msg> {
    vec![
        pasted(12, None),
        pasted(1, Some("Formal".into())),
        pasted_as_spoken(polish::LIMIT),
        pasted_as_spoken(polish::KEY),
        pasted_as_spoken(polish::NO_ANSWER),
        copied(),
        copy_failed(),
        nothing_heard(true),
        nothing_heard(false),
        cancelled(false),
        cancelled(true),
        no_key(),
        no_microphone(),
        microphone_blocked(),
        microphone_busy(),
        no_internet(),
        key_refused(),
        credit_used_up(),
        saved_recording_ready(String::new()),
    ]
}
