//! Everything Sondar tells you in the pill, in one place: what happened, then what to do about it.
//! Short, plain, true. If a message names a reason, the code that shows it has checked that reason.
use crate::deepgram::{Ended, Trouble};
use crate::paste::Why as NoPaste;
use crate::pill::{say, Act, Msg};
use crate::polish::{How, Why};

/// `style`: the one you asked for. `others`: another voice in the room was left out.
pub fn pasted(words: usize, how: How, style: Option<String>, others: bool) -> Msg {
    let why = match how {
        How::Failed(why) => why,
        How::Clean | How::Styled => {
            let tag = if how == How::Styled { style } else { None };
            return match others {
                true => say("Pasted", "another voice left out").stay(4.0),
                false => say("Pasted", &format!("{words} word{}", if words == 1 { "" } else { "s" })),
            }
            .style(tag);
        }
    };
    let text = match style {
        Some(s) => format!("Pasted, not in {s}"),
        None => "Pasted as spoken".into(),
    };
    let m = |more: &str| say(&text, more).stay(6.0);
    match why {
        Why::NoKey => m("it needs a Groq key").button("Open Settings", Act::OpenSettings),
        Why::KeyRefused => m("Groq key refused").button("Open Settings", Act::OpenSettings),
        Why::Limit => m("Groq limit reached"),
        Why::NoAnswer => m("Groq didn't answer"),
    }
}

/// No place to type into: your words are on the clipboard.
pub fn copied(why: NoPaste) -> Msg {
    match why {
        NoPaste::NoBox => say("Copied", "paste it anywhere").stay(6.0),
        NoPaste::Admin => say("Copied", "administrator window, paste it yourself").stay(8.0),
    }
}

pub fn copy_failed() -> Msg {
    say("Couldn't copy", "your words are in History").problem().button("Open", Act::OpenSettings).stay(8.0)
}

/// It took long, and you are somewhere else by now: nothing is pasted into the wrong place.
pub fn ready(text: String) -> Msg {
    say("Your words are ready", "").button("Copy", Act::Copy(text)).stay(12.0)
}

/// The recording stopped by itself. Nobody is waiting at a text box, so the words are yours to copy.
pub fn ended(why: Ended, text: String) -> Msg {
    let m = match why {
        Ended::MicLost => say("The microphone stopped", "").problem(),
        Ended::Quiet => say("Stopped, nobody was speaking", ""),
        Ended::TooLong => say("Stopped after an hour", ""),
        Ended::Away => say("Stopped while you were away", ""),
    };
    if text.is_empty() { m.stay(6.0) } else { m.button("Copy", Act::Copy(text)).stay(12.0) }
}

pub fn nothing_heard(silent_mic: bool) -> Msg {
    match silent_mic {
        true => say("Nothing heard", "is the microphone on?").button("Check", Act::SoundSettings).stay(6.0),
        false => say("Nothing heard", "speak a little closer").stay(4.0),
    }
}

/// `kept`: what became of your words, when there were enough of them to be worth keeping.
pub fn cancelled(kept: &str) -> Msg {
    say("Cancelled", kept).stay(if kept.is_empty() { 1.1 } else { 3.0 })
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

pub fn microphone_failed() -> Msg {
    say("The microphone didn't start", "").problem().button("Sound settings", Act::SoundSettings).stay(8.0)
}

/// The words could not be fetched. `kept`: the recording is safe and goes out by itself later.
pub fn not_sent(why: Trouble, kept: bool) -> Msg {
    let (text, later) = match why {
        Trouble::Offline => ("No internet", "recording saved, sends by itself"),
        Trouble::Down => ("Deepgram isn't answering", "recording saved, sends by itself"),
        Trouble::Limit => ("Deepgram is busy", "recording saved, sends by itself"),
        Trouble::Key => ("Deepgram key refused", "recording saved"),
        Trouble::Credit => ("Deepgram credit used up", "recording saved"),
        Trouble::Refused => ("Deepgram couldn't read this one", "recording saved"),
    };
    let m = say(text, if kept { later } else { "recording could not be saved" }).problem().stay(8.0);
    if matches!(why, Trouble::Key | Trouble::Credit) { m.button("Open Settings", Act::OpenSettings) } else { m }
}

/// A recording kept while offline has been written. It never takes over your clipboard: Copy is yours to press.
pub fn saved_recording_ready(text: String) -> Msg {
    say("Your saved recording is ready", "").button("Copy", Act::Copy(text)).stay(12.0)
}

/// All of them, for the pictures and the tests.
pub fn all() -> Vec<Msg> {
    let formal = || Some("Formal".to_string());
    let words = || "your words".to_string();
    vec![
        pasted(12, How::Clean, None, false),
        pasted(1, How::Styled, formal(), false),
        pasted(12, How::Clean, None, true),
        pasted(12, How::Failed(Why::Limit), None, false),
        pasted(12, How::Failed(Why::KeyRefused), formal(), false),
        pasted(12, How::Failed(Why::NoAnswer), formal(), false),
        pasted(12, How::Failed(Why::NoKey), formal(), false),
        copied(NoPaste::NoBox),
        copied(NoPaste::Admin),
        copy_failed(),
        ready(words()),
        ended(Ended::MicLost, words()),
        ended(Ended::Quiet, words()),
        ended(Ended::Quiet, String::new()),
        ended(Ended::TooLong, words()),
        ended(Ended::Away, words()),
        nothing_heard(true),
        nothing_heard(false),
        cancelled(""),
        cancelled("kept in History"),
        no_key(),
        no_microphone(),
        microphone_blocked(),
        microphone_busy(),
        microphone_failed(),
        not_sent(Trouble::Offline, true),
        not_sent(Trouble::Down, true),
        not_sent(Trouble::Limit, true),
        not_sent(Trouble::Key, true),
        not_sent(Trouble::Credit, true),
        not_sent(Trouble::Refused, true),
        not_sent(Trouble::Offline, false),
        saved_recording_ready(words()),
    ]
}
