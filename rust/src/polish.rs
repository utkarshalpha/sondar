//! Groq polish after you stop: fillers out, grammar and punctuation fixed, Hinglish kept in English letters.
//! The same prompts as sondar.py's cleanup(). Any problem: the plain transcript is pasted, never nothing.
use std::time::Duration;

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

fn ask(key: &str, model: &str, system: &str, text: &str, effort: &str, secs: u64) -> Result<String, u16> {
    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": format!("<dictation>{text}</dictation>")}],
        "temperature": 0,
        "reasoning_effort": effort,
        "max_completion_tokens": 3000, // a cap, so a model stuck thinking cannot use up the free minute's allowance
    });
    let r = ureq::post("https://api.groq.com/openai/v1/chat/completions")
        .timeout(Duration::from_secs(secs))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());
    match r {
        Ok(resp) => {
            // what is left of today's free uses, for Settings > Usage (no extra request needed)
            if let (Some(left), Some(limit)) = (resp.header("x-ratelimit-remaining-requests"), resp.header("x-ratelimit-limit-requests")) {
                let u = serde_json::json!({"model": model, "left": left.parse::<i64>().unwrap_or(-1), "limit": limit.parse::<i64>().unwrap_or(-1),
                    "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)});
                let _ = std::fs::write(crate::util::home().join("groq-usage.json"), u.to_string());
            }
            let v: serde_json::Value = resp.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or(0u16)?;
            let out = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
            if out.is_empty() {
                log(&format!("{model} gave an empty answer (finish: {})", v["choices"][0]["finish_reason"].as_str().unwrap_or("?")));
            }
            let out = out.trim_start_matches("<dictation>").trim_end_matches("</dictation>").trim().to_string();
            Ok(out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n"))
        }
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(e) => {
            log(&format!("groq network problem: {e}"));
            Err(0)
        }
    }
}

/// `lang` is the Deepgram language: "hi" (Hinglish in English letters), "multi" (Hindi + English, written in English), "en".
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

/// How the last clean-up went: OK, NO_ANSWER (busy or offline), KEY (refused), LIMIT (both models full).
/// Anything but OK means the words went out as spoken.
pub static WHY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const OK: u8 = 0;
pub const NO_ANSWER: u8 = 1;
pub const KEY: u8 = 2;
pub const LIMIT: u8 = 3;
/// The main model was full today and the backup model did the work.
pub static ON_BACKUP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_why(w: u8) {
    WHY.store(w, std::sync::atomic::Ordering::Relaxed);
}

/// Clean-up can be turned off in Settings: then your words go out exactly as heard.
pub fn cleanup_on() -> bool {
    crate::util::load_json("settings.json")["cleanup"].as_bool().unwrap_or(true)
}

pub fn cleanup(text: &str, lang: &str) -> String {
    set_why(OK);
    ON_BACKUP.store(false, std::sync::atomic::Ordering::Relaxed);
    let roman = lang == "hi";
    let plain = if roman { hinglish(text) } else { text.to_string() };
    let key = crate::util::key("groq");
    if key.is_empty() || plain.split_whitespace().count() <= 2 || !cleanup_on() {
        return plain;
    }
    let (prompt, effort) = match lang {
        "hi" => (format!("{CLEANUP}{HINGLISH_NOTE}"), "low"),
        "multi" => (format!("{}{MIXED_NOTE}", CLEANUP.replace(" and language;", ";")), "medium"),
        _ => (CLEANUP.to_string(), "low"),
    };
    let prompt = format!("{prompt}{}", words_note());
    let room = if lang == "en" { 1.5 } else { 2.5 };
    for model in MODELS {
        match ask(&key, model, &prompt, &plain, effort, 8) {
            Ok(out) if !out.is_empty() && (out.chars().count() as f64) < plain.chars().count() as f64 * room + 20.0 => {
                set_why(OK);
                return if roman { hinglish(&out) } else { out };
            }
            Ok(out) => {
                log(&format!("polish rejected: {}", out.chars().take(200).collect::<String>()));
                break;
            }
            Err(429) => {
                log(&format!("groq limit reached on {model}"));
                ON_BACKUP.store(true, std::sync::atomic::Ordering::Relaxed);
                set_why(LIMIT);
                continue;
            }
            Err(401..=403) => {
                set_why(KEY);
                break;
            }
            Err(_) => {
                set_why(NO_ANSWER);
                break;
            }
        }
    }
    if WHY.load(std::sync::atomic::Ordering::Relaxed) == OK {
        set_why(NO_ANSWER); // rejected answer
    }
    plain
}

/// Ctrl+Shift+Win: written in your style ("formal", "prompt", "genz" or one of yours, "u:<name>"). Any problem: Clean instead, never nothing.
pub fn rewrite(text: &str, lang: &str, mode: &str) -> String {
    set_why(OK);
    let mine = mode.strip_prefix("u:").and_then(|n| crate::styles::mine().into_iter().find(|(x, _)| x == n)).map(|(_, r)| r);
    if mode.starts_with("u:") && mine.is_none() {
        return cleanup(text, lang); // the style was removed: Clean
    }
    let built_in = mine.is_none();
    let custom_base;
    let (base, mut times, extra) = match mode {
        "prompt" => (crate::styles::PROMPT, 3.0, 400.0),
        "genz" => (crate::styles::GENZ, 2.0, 120.0),
        _ if mine.is_some() => {
            let rules: String = mine.unwrap_or_default().chars().take(600).collect();
            custom_base = format!("{}\n<style>{}</style>", crate::styles::CUSTOM, rules.replace('<', "(").replace('>', ")"));
            (custom_base.as_str(), 3.0, 400.0)
        }
        _ => (crate::styles::FORMAL, 2.0, 160.0),
    };
    let key = crate::util::key("groq");
    let plain = if lang == "hi" { hinglish(text) } else { text.to_string() };
    if key.is_empty() || plain.split_whitespace().count() <= 2 {
        return cleanup(text, lang);
    }
    let mut prompt = format!("{base}{}", words_note());
    if lang == "multi" {
        times += 1.0;
        prompt.push_str(MIXED_NOTE);
    }
    // the main model thinks a little; the backup model thinks briefly (thinking longer, it went round in circles and answered nothing)
    let tries: Vec<(&str, &str)> = vec![(MODELS[0], "medium"), (MODELS[0], "low"), (MODELS[1], "low")];
    let mut i = 0;
    while i < tries.len() {
        let (model, effort) = tries[i];
        i += 1;
        match ask(&key, model, &prompt, &plain, effort, 15) {
            Ok(out) if !out.is_empty() && !out.contains("```") && (out.chars().count() as f64) < plain.chars().count() as f64 * times + extra => {
                let out = out.replace("**", "");
                return out;
            }
            Ok(out) if out.is_empty() && effort == "medium" => continue, // the same model again, thinking less
            Ok(out) => {
                log(&format!("{mode} rejected: {}", out.chars().take(200).collect::<String>()));
                break;
            }
            Err(429) => {
                log(&format!("groq limit reached on {model}"));
                ON_BACKUP.store(true, std::sync::atomic::Ordering::Relaxed);
                if model == MODELS[0] && effort == "medium" {
                    i += 1; // this model is full: straight to the backup
                }
                continue;
            }
            Err(_) => break,
        }
    }
    cleanup(text, lang)
}
