//! Groq, after you stop: fillers out, grammar and punctuation fixed, Hinglish kept in English letters. Or written in the
//! style you asked for. Any problem: your words go out as you said them and the pill says why. Never nothing.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::hinglish::hinglish;
use crate::util::log;

const CLEANUP: &str = "You clean up dictated text before it is pasted. Remove filler words (um, uh, like, you know), \
false starts and repeats. When the speaker corrects themselves (\"no wait\", \"actually\", \"I mean\"), \
keep only the corrected version. Fix grammar, punctuation and capitalisation. If they dictate a list, \
format it as a list. Spoken \"new line\" / \"new paragraph\" become line breaks. Keep their words, tone \
and language; do not summarise, answer questions, or add anything. Reply with the cleaned text only. \
Keep existing line breaks. Keep names and brand spellings exactly as given.";

const HINGLISH_NOTE: &str = "\nThe person speaks Indian English and Hinglish (Hindi and English mixed). The Hindi words are already \
written in English letters the way Indians type Hinglish in chat (\"tum kya kar rahe ho\", \"kal milte hain\"): keep them exactly \
like that, do not translate anything, and keep every Hindi word Hindi and every English word English, in the same order. Keep names \
exactly as spelled. Fix only English words that were spelled by sound (for example \"let\" meaning late, \"mitting\" meaning meeting), \
obvious number glitches: a number heard twice, as a digit and as a word in English or Hindi (\"5 five:zero\", \"5 panch\", \"10 das\") -> just the digit (\"5\", \"10\"), capital letters and punctuation. Never use Devanagari or Urdu script.";

const MIXED_NOTE: &str = "\nThey speak Hindi, English or a mix of both. The transcript may show Hindi in Devanagari or in Roman letters, \
and English words in either. Always write the result in natural, fluent English: translate the Hindi, keep English words, names, \
numbers and technical terms as they are, and keep the meaning, tone and every detail. Casual fillers like \"yaar\", \"bhai\", \"arre\", \
\"accha\", \"matlab\" and \"na\" are not words to translate; drop them. Never leave Devanagari or Hindi words in the result.";

const MODELS: [&str; 2] = ["openai/gpt-oss-120b", "openai/gpt-oss-20b"]; // the second has its own limit when the first is full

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
    /// both models are full for now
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

/// Your words, ready to paste. `lang` is Deepgram's: "hi" (Hinglish in English letters), "multi" (Hindi and English, written
/// in English), "en". `style` as styles.rs names it ("formal", "prompt" or "u:<name>"), or none for the light clean-up.
pub fn write(heard: &str, lang: &str, style: Option<&str>) -> Written {
    let plain = roman(heard.trim());
    let on = crate::util::load_json("settings.json")["cleanup"].as_bool().unwrap_or(true);
    let key = crate::util::key("groq");
    // nothing to improve in a word or two
    if plain.split_whitespace().count() <= 2 || (style.is_none() && (!on || key.is_empty())) {
        return Written { text: plain, how: How::Clean };
    }
    if key.is_empty() {
        return Written { text: plain, how: How::Failed(Why::NoKey) };
    }
    let mut failed = None;
    if let Some(style) = style {
        match styled(&key, &plain, lang, style) {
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
    let (prompt, effort) = match lang {
        "hi" => (format!("{CLEANUP}{HINGLISH_NOTE}"), "low"),
        "multi" => (format!("{}{MIXED_NOTE}", CLEANUP.replace(" and language;", ";")), "medium"),
        _ => (CLEANUP.to_string(), "low"),
    };
    let prompt = format!("{prompt}{}", words_note());
    let mut no = No::Silent;
    for model in MODELS {
        match ask(key, model, &prompt, plain, effort, 8) {
            Ok(out) if fair(&out, plain, lang) => return Ok(roman(&out)),
            Ok(out) => {
                log(&format!("clean-up not used: {} letters for {}", out.chars().count(), plain.chars().count()));
                return Err(No::Useless);
            }
            Err(No::Limit) => no = No::Limit, // the other model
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

fn styled(key: &str, plain: &str, lang: &str, style: &str) -> Result<String, No> {
    let own;
    let (base, mut times, extra) = match style.strip_prefix("u:") {
        Some(name) => {
            let rules = crate::styles::mine().into_iter().find(|(n, _)| n == name).map(|(_, r)| r).ok_or(No::Useless)?; // it was removed
            let rules: String = rules.chars().take(600).collect();
            own = format!("{}\n<style>{}</style>", crate::styles::CUSTOM, rules.replace('<', "(").replace('>', ")"));
            (own.as_str(), 3.0, 400.0)
        }
        None if style == "prompt" => (crate::styles::PROMPT, 3.0, 400.0),
        None => (crate::styles::FORMAL, 2.0, 160.0),
    };
    let mut prompt = format!("{base}{}", words_note());
    if lang == "multi" {
        times += 1.0;
        prompt.push_str(MIXED_NOTE);
    }
    // the main model thinks a little; the backup model thinks briefly (thinking longer, it went round in circles and answered nothing)
    let mut no = No::Useless;
    for (model, effort) in [(MODELS[0], "medium"), (MODELS[0], "low"), (MODELS[1], "low")] {
        if no == No::Limit && model == MODELS[0] {
            continue; // this model is full: straight to the backup
        }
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
