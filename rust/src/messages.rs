//! Everything Sondar tells you in the pill, in one place. It speaks up only when your words are not where you wanted
//! them, or when it needs something from you: no advice, no questions, and not a word about a press that came to nothing.
//! If a message names a reason, the code that shows it has checked that reason.
use crate::dashboard::{HISTORY, SETTINGS};
use crate::audio::NoMic;
use crate::deepgram::{Ended, Trouble};
use crate::pill::{say, Act, Msg};
use crate::polish::{How, Why};

/// `style`: the one you asked for. `again`: you have already been told why the clean-up does not work right now.
pub fn pasted(how: How, style: Option<String>, again: bool) -> Msg {
    let why = match how {
        How::Clean => return say("Pasted", ""),
        How::Styled => return say("Pasted", "").style(style),
        How::Failed(why) => why,
    };
    let text = match style {
        Some(s) => format!("Pasted, not in {s}"),
        None if again || why == Why::NoAnswer => return say("Pasted as spoken", ""),
        None => "Pasted as spoken".into(),
    };
    let m = |more: &str| say(&text, more).stay(6.0);
    match why {
        Why::NoKey => m("it needs a Groq key").button("Open Settings", Act::Open(SETTINGS)),
        Why::KeyRefused => m("Groq key refused").button("Open Settings", Act::Open(SETTINGS)),
        Why::Limit => m("Groq limit reached"),
        Why::NoAnswer => m("Groq couldn't do it"),
    }
}

/// No place to type into, or a window that runs as administrator, where Windows lets no other program type.
pub fn on_clipboard() -> Msg {
    say("Copied to clipboard", "").stay(6.0)
}

/// You pressed Copy.
pub fn copied() -> Msg {
    say("Copied", "")
}

pub fn copy_failed() -> Msg {
    say("Couldn't copy", "").problem().button("Open", Act::Open(HISTORY)).stay(8.0)
}

/// It took long, and you are somewhere else by now: nothing is pasted into the wrong place.
pub fn ready(text: String) -> Msg {
    say("Your words are ready", "").button("Copy", Act::Copy(text)).stay(12.0)
}

/// The recording stopped by itself. Nobody is waiting at a text box, so the words are yours to copy. None: there are no
/// words, and nothing to say about that.
pub fn ended(why: Ended, text: String) -> Option<Msg> {
    let m = match why {
        Ended::MicLost => say("The microphone stopped", "").problem(),
        Ended::TooLong => say("Stopped after an hour", ""),
        Ended::Quiet | Ended::Away => say("Your words are ready", ""),
    };
    if !text.is_empty() {
        return Some(m.button("Copy", Act::Copy(text)).stay(12.0));
    }
    (why == Ended::MicLost).then(|| m.stay(6.0))
}

/// Esc, after you had said something. It happens by mistake too: one click brings your words back.
pub fn cancelled(text: String) -> Msg {
    say("Cancelled", "").button("Copy", Act::Copy(text)).stay(5.0)
}

pub fn no_key() -> Msg {
    say("Add your Deepgram key to start", "").button("Open Settings", Act::Open(SETTINGS)).stay(8.0)
}

/// There is no sound to be had.
pub fn no_sound(why: &NoMic) -> Msg {
    let m = |text: &str| say(text, "").problem().stay(8.0);
    match why {
        NoMic::Missing => m("No microphone found").button("Sound settings", Act::SoundSettings),
        NoMic::Blocked => m("Windows is blocking the microphone").button("Microphone settings", Act::MicSettings),
        NoMic::Busy => m("Another app is using the microphone"),
        NoMic::Other(_) => microphone_failed(),
    }
}

pub fn microphone_failed() -> Msg {
    say("The microphone didn't start", "").problem().button("Sound settings", Act::SoundSettings).stay(8.0)
}

/// The words could not be fetched. `kept`: the recording is safe and goes out by itself. (Without internet the pill waits
/// instead, see writer.rs. It comes here only when the disk would not keep the recording.)
pub fn not_sent(why: Trouble, kept: bool) -> Msg {
    let text = match why {
        Trouble::Offline => "No internet",
        Trouble::Down => "Deepgram isn't answering",
        Trouble::Limit => "Deepgram is busy",
        Trouble::Key => "Deepgram key refused",
        Trouble::Credit => "Deepgram credit used up",
        Trouble::Refused => "Deepgram couldn't read this one",
    };
    let more = match (kept, why) {
        (false, _) => "the recording could not be saved",
        (true, Trouble::Refused) => "", // it stays on this PC, but no second try would help
        (true, _) => "saved for later",
    };
    let m = say(text, more).problem().stay(8.0);
    match why {
        Trouble::Key => m.button("Open Settings", Act::Open(SETTINGS)),
        Trouble::Credit => m.button("Open Settings", Act::Open(SETTINGS)),
        _ => m,
    }
}

/// A recording kept while offline has been written. It never takes over your clipboard: Copy is yours to press.
pub fn saved_recording_ready(text: String) -> Msg {
    say("Your saved recording is ready", "").button("Copy", Act::Copy(text)).stay(12.0)
}

/// All of them, for the pictures and the tests.
pub fn all() -> Vec<Msg> {
    let formal = || Some("Formal".to_string());
    let words = || "your words".to_string();
    let mut v = vec![
        pasted(How::Clean, None, false),
        pasted(How::Styled, formal(), false),
        pasted(How::Failed(Why::Limit), None, false),
        pasted(How::Failed(Why::Limit), None, true),
        pasted(How::Failed(Why::KeyRefused), None, false),
        pasted(How::Failed(Why::NoKey), formal(), false),
        pasted(How::Failed(Why::KeyRefused), formal(), false),
        pasted(How::Failed(Why::Limit), formal(), true),
        pasted(How::Failed(Why::NoAnswer), formal(), false),
        on_clipboard(),
        copied(),
        copy_failed(),
        ready(words()),
        cancelled(words()),
        no_key(),
        no_sound(&NoMic::Missing),
        no_sound(&NoMic::Blocked),
        no_sound(&NoMic::Busy),
        microphone_failed(),
        not_sent(Trouble::Down, true),
        not_sent(Trouble::Limit, true),
        not_sent(Trouble::Key, true),
        not_sent(Trouble::Credit, true),
        not_sent(Trouble::Refused, true),
        not_sent(Trouble::Offline, false),
        saved_recording_ready(words()),
    ];
    v.extend([Ended::MicLost, Ended::TooLong].into_iter().filter_map(|why| ended(why, words())));
    v.extend(ended(Ended::MicLost, String::new()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press that came to nothing is nobody's business, and what helps nobody is not said.
    #[test]
    fn the_pill_says_only_what_you_need() {
        for why in [Ended::Quiet, Ended::TooLong, Ended::Away] {
            assert!(ended(why, String::new()).is_none(), "{why:?}");
        }
        for m in all() {
            let line = m.line();
            assert!(!line.contains('?') && !line.to_lowercase().contains("please"), "{line}");
            assert!(line.chars().count() < 75, "{line}");
        }
        // the reason why the clean-up fails is told once, a style you asked for and did not get every time
        assert_eq!(pasted(How::Failed(Why::Limit), None, false).line(), "Pasted as spoken | Groq limit reached");
        assert_eq!(pasted(How::Failed(Why::Limit), None, true).line(), "Pasted as spoken | ");
        assert_eq!(pasted(How::Failed(Why::Limit), Some("Formal".into()), true).line(), "Pasted, not in Formal | Groq limit reached");
    }
}
