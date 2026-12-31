//! Groq, after you stop: fillers out, grammar and punctuation fixed, Hinglish kept in English letters. Or written in the
//! style you asked for. Any problem: your words go out as you said them and the pill says why. Never nothing.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::hinglish::hinglish;
use crate::util::log;

const CLEANUP: &str = "You clean up dictated text before it is pasted. The speech-to-text step mishears words: it writes a real word \
that sounds like the one that was said but makes no sense there. So read all of it first and work out what the person is talking about. \
Then check each word against that subject, and where a word does not fit but one that sounds like it does, write the one that fits. \
In talk about storage and deploying, \"put it in the history packet\" is \"put it in the S3 bucket\" and \"what rights does IIM give\" is \
\"what rights does IAM give\"; in talk about cooking, \"two cups of flower\" is \"two cups of flour\". Change a word only when the \
subject makes it clear and the new word sounds like the one you see (never swap in a word just because its meaning fits); if you cannot tell what was said, leave it as it is, and never guess the name of a person, a number, a date or an amount. \
Remove filler words (um, uh, like, you know), false starts and repeats. When the speaker corrects themselves (\"no wait\", \"actually\", \"I mean\"), \
keep only the corrected version. Fix grammar, punctuation and capitalisation. If they dictate a list, \
format it as a list. Spoken \"new line\" / \"new paragraph\" become line breaks. Apart from that keep their words, tone \
and language; do not summarise, answer questions, or add anything. Reply with the cleaned text only. \
Keep existing line breaks.";

const HINGLISH_NOTE: &str = "\nThe person speaks Indian English and Hinglish (Hindi and English mixed). The Hindi words are already \
written in English letters the way Indians type Hinglish in chat (\"tum kya kar rahe ho\", \"kal milte hain\"): leave their \
spelling as it is, do not translate anything, and keep Hindi words Hindi and English words English, in the same order. Misheard words are fixed \
here too, in both languages: \"history mein packet bana do\" is \"S3 mein bucket bana do\", \"file bechkar dekho\" (selling) is \"file bhejkar dekho\" \
(sending). A sentence in English can hold one word that was heard as Hindi by mistake. Only when it breaks the sentence and an English word that \
sounds like it repairs it, write that English word (\"open the ham page\" is \"open the home page\", \"please check ek again\" is \"please check it \
again\"). The small words people add when they talk are meant and always stay: bhai, yaar, haan, na, bas, matlab, theek hai (\"check it once, \
bhai\", \"this is good yaar\"). Also fix English words that were spelled by sound (for example \"let\" meaning late, \"mitting\" meaning meeting), \
obvious number glitches: a number heard twice, as a digit and as a word in English or Hindi (\"5 five:zero\", \"5 panch\", \"10 das\") -> just the digit (\"5\", \"10\"), capital letters and punctuation. Never use Devanagari or Urdu script.";

/// Asked in this order; each has its own free limit a day. With each: how much it thinks, and the longest dictation (in letters)
/// that fits into its limit a minute. The second is a preview at Groq: should they take it away, the third is asked.
const MODELS: [(&str, &str, usize); 3] =
    [("openai/gpt-oss-120b", "low", usize::MAX), ("qwen/qwen3.8-27b", "none", 2500), ("openai/gpt-oss-20b", "low", usize::MAX)];

/// Until when a model is full, as Groq said, and with which key: asking it sooner would only keep you waiting.
static FULL: Mutex<Vec<(String, String, Instant)>> = Mutex::new(Vec::new());

fn full(key: &str, model: &str) -> bool {
    let mut f = FULL.lock().unwrap_or_else(|e| e.into_inner());
    f.retain(|x| x.2 > Instant::now());
    f.iter().any(|x| x.0 == key && x.1 == model)
}

/// What became of your words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// written in the style you asked for
    Styled,
    /// cleaned up; or there was nothing to do: a word or two, or clean-up is switched off
    Clean,
    /// it did not work out: as you said them, or only cleaned up when you asked for a style
    Failed(Why),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    NoKey,
    KeyRefused,
    /// all models are full for now
    Limit,
    NoAnswer,
}

pub struct Written {
    pub text: String,
    pub how: How,
}

/// Hindi in English letters; everything else stays as it is.
pub fn roman(text: &str) -> String {
    hinglish(text)
}

/// Why one question to the model brought nothing.
#[derive(Debug, PartialEq)]
enum No {
    Limit,
    Key,
    Silent,
    /// it answered, but not with your words: empty, cut off, a refusal, far too long
    Useless,
}

impl No {
    fn why(self) -> Why {
        match self {
            No::Limit => Why::Limit,
            No::Key => Why::KeyRefused,
            _ => Why::NoAnswer,
        }
    }
}

/// The model sometimes answers the dictation, or excuses itself, instead of writing it.
fn excuse(out: &str, said: &str) -> bool {
    let (out, said) = (out.to_lowercase().replace('\u{2019}', "'"), said.to_lowercase());
    ["i'm sorry, but", "i am sorry, but", "sorry, i can't", "sorry, but i can't", "i can't help", "i cannot help", "i can't assist", "i cannot assist", "as an ai"]
        .iter()
        .any(|x| out.starts_with(x) && !said.contains(x))
}

fn ask(key: &str, model: &str, system: &str, text: &str, effort: &str, secs: u64) -> Result<String, No> {
    if full(key, model) {
        return Err(No::Limit);
    }
    let letters = text.chars().count() as u64;
    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": format!("<dictation>{}</dictation>", text.replace("</dictation>", ""))}],
        "temperature": 0,
        "reasoning_effort": effort,
        // a cap, so a model stuck thinking cannot use up the free minute's allowance; long dictations get the room they need
        "max_completion_tokens": (1200 + letters * 6 / 10).clamp(3000, 32_000),
    });
    let web = ureq::AgentBuilder::new().tls_config(crate::deepgram::tls()).build();
    let r = web
        .post("https://api.groq.com/openai/v1/chat/completions")
        .timeout(Duration::from_secs(secs + letters / 400))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());
    let resp = match r {
        Ok(resp) => resp,
        Err(ureq::Error::Status(code @ (429 | 413), r)) => {
            // 413: only this text is too long for it
            let wait = r.header("retry-after").and_then(|s| s.parse::<f32>().ok()).filter(|_| code == 429).unwrap_or(0.0).clamp(0.0, 1800.0);
            log(&format!("groq limit reached on {model}, free again in {wait} s"));
            FULL.lock().unwrap_or_else(|e| e.into_inner()).push((key.into(), model.into(), Instant::now() + Duration::from_secs_f32(wait)));
            return Err(No::Limit);
        }
        Err(ureq::Error::Status(code @ (400 | 404), _)) => {
            log(&format!("groq refused {model}: {code}")); // it no longer offers this model, or not for this text: the next one is asked
            return Err(No::Useless);
        }
        Err(ureq::Error::Status(code, _)) => {
            log(&format!("groq said {code}"));
            return Err(if matches!(code, 401..=403) { No::Key } else { No::Silent });
        }
        Err(ureq::Error::Transport(e)) => {
            log(&format!("groq did not answer: {:?}", e.kind()));
            return Err(No::Silent);
        }
    };
    // what is left of today's free uses, for Settings > Usage (no extra request needed)
    if let (Some(left), Some(limit)) = (resp.header("x-ratelimit-remaining-requests"), resp.header("x-ratelimit-limit-requests")) {
        let u = serde_json::json!({"model": model, "left": left.parse::<i64>().unwrap_or(-1), "limit": limit.parse::<i64>().unwrap_or(-1),
            "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)});
        crate::util::write_safely(&crate::util::home().join("groq-usage.json"), u.to_string().as_bytes());
    }
    let v: serde_json::Value = resp.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or(No::Silent)?;
    let end = v["choices"][0]["finish_reason"].as_str().unwrap_or("?");
    let out = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim();
    let out = out.trim_start_matches("<dictation>").trim_end_matches("</dictation>").trim();
    if out.is_empty() || end != "stop" || excuse(out, text) {
        log(&format!("{model} gave no use: {} letters for {letters}, finish {end}", out.chars().count()));
        return Err(No::Useless);
    }
    Ok(out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n"))
}

/// The Dictionary words, as a line for the prompts.
fn words_note() -> String {
    let w = crate::util::words();
    let names = "\n\nSpeech-to-text often spells well-known names by sound. Write tools, products and tech terms with their real spelling \
(\"Cubanities\" is Kubernetes, \"Zenkins\" is Jenkins, \"Argo CD\", \"LRU cache\", \"JavaScript\").";
    if w.is_empty() {
        return names.into();
    }
    format!("{names}\n\nThe speaker's own words. When one of these was said (even if heard slightly differently), use it. \
If a word in this list is itself a misspelling of a well-known name, write the real name: {}.", w.join(", "))
}

/// Your words, ready to paste. `lang` is Deepgram's: "hi" (Hinglish in English letters) or "en".
pub fn write(heard: &str, lang: &str, style: Option<&str>) -> Written {
    let mut w = written(heard, lang, style);
    if crate::util::load_json("settings.json")["small_letters"].as_bool().unwrap_or(false) {
        w.text = w.text.to_lowercase(); // done here, last of all, so it holds for every style and without a clean-up too
    }
    w
}

/// "By the way" is sometimes heard as the Hindi word for brother: "bhaee the way, it works". With a comma after it nobody means
/// that, and the clean-up is told to leave "bhai" alone. "Bhai, the way you did it" has no comma there and stays.
fn by_the_way(text: &str) -> String {
    ["bhaee the way,", "bhaee, the way,", "bhai the way,", "bhai, the way,"].iter().fold(text.to_string(), |t, wrong| t.replace(wrong, "by the way,"))
}

fn written(heard: &str, lang: &str, style: Option<&str>) -> Written {
    let plain = roman(heard.trim());
    let on = crate::util::load_json("settings.json")["cleanup"].as_bool().unwrap_or(true);
    let key = crate::util::key("groq");
    // nothing to improve in a word or two
    if plain.split_whitespace().count() <= 2 || (style.is_none() && (!on || key.is_empty())) {
        return Written { text: plain, how: How::Clean };
    }
    let plain = by_the_way(&plain);
    if key.is_empty() {
        return Written { text: plain, how: How::Failed(Why::NoKey) };
    }
    let mut failed = None;
    if let Some(style) = style {
        match styled(&key, &plain, style) {
            Ok(text) => return Written { text, how: How::Styled },
            Err(No::Useless) => failed = Some(Why::NoAnswer), // the light clean-up may still work
            Err(no) => return Written { text: plain, how: How::Failed(no.why()) }, // it would fail the same way: do not wait again
        }
    }
    if on {
        match clean(&key, &plain, lang) {
            Ok(text) => return Written { text, how: failed.map_or(How::Clean, How::Failed) },
            Err(no) => failed = failed.or(Some(no.why())),
        }
    }
    Written { text: plain, how: failed.map_or(How::Clean, How::Failed) }
}

fn clean(key: &str, plain: &str, lang: &str) -> Result<String, No> {
    let prompt = format!("{CLEANUP}{}{}", if lang == "hi" { HINGLISH_NOTE } else { "" }, words_note());
    let mut no = No::Silent;
    for (model, effort, longest) in MODELS {
        if plain.chars().count() > longest {
            continue;
        }
        match ask(key, model, &prompt, plain, effort, 8) {
            Ok(out) if fair(&out, plain, lang) => return Ok(roman(&out)),
            Ok(out) => {
                log(&format!("clean-up not used: {} letters for {}", out.chars().count(), plain.chars().count()));
                no = No::Useless; // the next model may do better
            }
            Err(e @ (No::Limit | No::Useless)) => no = e,
            Err(e) => return Err(e),
        }
    }
    Err(no)
}

/// A clean-up keeps about the length. Much longer: it added something. Much shorter: it left out what you said.
fn fair(out: &str, plain: &str, lang: &str) -> bool {
    let (a, b) = (out.chars().count() as f64, plain.chars().count() as f64);
    a < b * if lang == "en" { 1.5 } else { 2.5 } + 20.0 && (b < 200.0 || a > b * 0.35)
}

fn styled(key: &str, plain: &str, style: &str) -> Result<String, No> {
    let own;
    let (base, times, extra) = match style.strip_prefix("u:") {
        Some(name) => {
            let rules = crate::styles::mine().into_iter().find(|(n, _)| n == name).map(|(_, r)| r).ok_or(No::Useless)?; // it was removed
            let rules: String = rules.chars().take(600).collect();
            own = format!("{}\n<style>{}</style>", crate::styles::CUSTOM, rules.replace('<', "(").replace('>', ")"));
            (own.as_str(), 3.0, 400.0)
        }
        None if style == "prompt" => (crate::styles::PROMPT, 3.0, 400.0),
        None => (crate::styles::FORMAL, 2.0, 160.0),
    };
    let prompt = format!("{base}{}", words_note());
    // the main model thinks a little; the others think briefly or not at all (thinking longer, the small one went round in circles and answered nothing)
    let (mut no, mut asked) = (No::Useless, "");
    for (model, effort, longest) in [(MODELS[0].0, "medium", usize::MAX)].into_iter().chain(MODELS) {
        if plain.chars().count() > longest || (no == No::Limit && model == asked) {
            continue; // too long for this one, or it just said that it is full
        }
        asked = model;
        match ask(key, model, &prompt, plain, effort, 15) {
            Ok(out) if !out.contains("```") && (out.chars().count() as f64) < plain.chars().count() as f64 * times + extra => {
                // bold marks come in pairs; a single one is part of what you said
                return Ok(if out.matches("**").count() % 2 == 0 { out.replace("**", "") } else { out });
            }
            Ok(out) => {
                log(&format!("style not used: {} letters for {}", out.chars().count(), plain.chars().count()));
                return Err(No::Useless);
            }
            Err(No::Useless) => no = No::Useless, // once more, thinking less
            Err(No::Limit) => no = No::Limit,
            Err(e) => return Err(e),
        }
    }
    Err(no)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_the_way_is_not_a_brother() {
        assert_eq!(by_the_way(&roman("भाई the way, it works")), "by the way, it works");
        assert_eq!(by_the_way(&roman("भाई, the way you did it is great")), "bhaee, the way you did it is great");
    }

    #[test]
    fn excuses_are_not_pasted_but_your_own_sorry_is() {
        assert!(excuse("I\u{2019}m sorry, but I can't help with that.", "tell him the report is late"));
        assert!(!excuse("I'm sorry, but the report will be late.", "i'm sorry, but the report will be late"));
        assert!(!excuse("Sorry for the delay, the report is ready.", "sorry yaar delay ho gaya report ready hai"));
    }

    #[test]
    fn a_clean_up_that_drops_or_adds_a_lot_is_not_used() {
        let said = "word ".repeat(100);
        assert!(fair(&"word ".repeat(80), &said, "en"));
        assert!(!fair(&"word ".repeat(20), &said, "en"));
        assert!(!fair(&"word ".repeat(200), &said, "en"));
        assert!(fair("Ok.", "um ok so yeah ok", "en"));
    }
}
