//! Hindi script in English letters, the way people type Hinglish ("तुम क्या कर रहे हो" -> "tum kya kar rahe ho").
//! A line-for-line port of `hinglish()` in sondar.py; the tests hold it to that function's own output.

fn cons(c: &str) -> Option<&'static str> {
    Some(match c {
        "क" => "k", "ख" => "kh", "ग" => "g", "घ" => "gh", "ङ" => "n", "च" => "ch", "छ" => "chh", "ज" => "j",
        "झ" => "jh", "ञ" => "n", "ट" => "t", "ठ" => "th", "ड" => "d", "ढ" => "dh", "ण" => "n", "त" => "t",
        "थ" => "th", "द" => "d", "ध" => "dh", "न" => "n", "प" => "p", "फ" => "ph", "ब" => "b", "भ" => "bh",
        "म" => "m", "य" => "y", "र" => "r", "ल" => "l", "व" => "v", "श" => "sh", "ष" => "sh", "स" => "s",
        "ह" => "h", "क़" => "q", "ख़" => "kh", "ग़" => "g", "ज़" => "z", "ड़" => "d", "ढ़" => "dh", "फ़" => "f",
        "य़" => "y",
        _ => return None,
    })
}

fn vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' => "a", 'आ' => "aa", 'इ' => "i", 'ई' => "ee", 'उ' => "u", 'ऊ' => "u", 'ए' => "e", 'ऐ' => "ai",
        'ओ' => "o", 'औ' => "au", 'ऋ' => "ri", 'ऑ' => "o", 'ॲ' => "e",
        _ => return None,
    })
}

fn sign(c: char) -> Option<&'static str> {
    Some(match c {
        'ा' => "a", 'ि' => "i", 'ी' => "i", 'ु' => "u", 'ू' => "u", 'े' => "e", 'ै' => "ai", 'ो' => "o",
        'ौ' => "au", 'ृ' => "ri", 'ॉ' => "o", 'ॅ' => "e",
        _ => return None,
    })
}

fn known(w: &str) -> Option<&'static str> {
    Some(match w {
        "में" => "mein", "मैं" => "main", "है" => "hai", "हैं" => "hain", "नहीं" => "nahi", "हूँ" => "hoon",
        "हूं" => "hoon", "क्यों" => "kyun", "यहाँ" => "yahan", "यहां" => "yahan", "वहाँ" => "wahan",
        "वहां" => "wahan", "हाँ" => "haan", "हां" => "haan", "ठीक" => "theek", "और" => "aur", "भी" => "bhi",
        "तो" => "to", "कि" => "ki", "थी" => "thi", "हम" => "hum", "तुम" => "tum", "आप" => "aap",
        "मुझे" => "mujhe", "उसे" => "use", "कहाँ" => "kahan", "कहां" => "kahan",
        _ => return None,
    })
}

struct Unit {
    c: String,
    v: String,
    inherent: bool,
}

fn word(w: &str) -> String {
    if let Some(k) = known(w) {
        return k.into();
    }
    let ch: Vec<char> = w.chars().collect();
    let mut u: Vec<Unit> = Vec::new();
    let mut i = 0;
    while i < ch.len() {
        let mut c = ch[i].to_string();
        if i + 1 < ch.len() && ch[i + 1] == '़' && cons(&format!("{c}़")).is_some() {
            c.push('़');
            i += 1;
        }
        let first = c.chars().next().unwrap();
        if let Some(k) = cons(&c) {
            u.push(Unit { c: k.into(), v: "a".into(), inherent: true });
        } else if first == '्' && !u.is_empty() {
            let last = u.last_mut().unwrap();
            last.v.clear();
            last.inherent = false;
            if i + 1 < ch.len() {
                if let Some(next) = cons(&ch[i + 1].to_string()) {
                    last.c.push_str(next);
                    last.v = "a".into();
                    last.inherent = true;
                    i += 1;
                }
            }
        } else if let (Some(s), false) = (sign(first), u.is_empty()) {
            let last = u.last_mut().unwrap();
            last.v = s.into();
            last.inherent = false;
        } else if let Some(v) = vowel(first) {
            u.push(Unit { c: String::new(), v: v.into(), inherent: false });
        } else if (first == 'ं' || first == 'ँ') && !u.is_empty() {
            u.last_mut().unwrap().v.push('n');
        } else if first == 'ः' && !u.is_empty() {
            u.last_mut().unwrap().v.push('h');
        } else if first == '।' || first == '॥' {
            u.push(Unit { c: String::new(), v: ".".into(), inherent: false });
        } else if ('०'..='९').contains(&first) {
            u.push(Unit { c: String::new(), v: char::from_digit(first as u32 - '०' as u32, 10).unwrap_or('0').to_string(), inherent: false });
        } else {
            u.push(Unit { c: String::new(), v: c.clone(), inherent: false });
        }
        i += 1;
    }
    let n = u.len();
    // the silent "a": at the end of a word, and between a vowel and a full vowel in the middle
    for k in (1..n).rev() {
        if !(u[k].inherent && !u[k].c.is_empty()) {
            continue;
        }
        if k == n - 1 || (k + 1 < n && !u[k + 1].c.is_empty() && !u[k + 1].inherent && !u[k - 1].v.is_empty()) {
            u[k].v.clear();
        }
    }
    // a long "aa" in a closed last syllable: "naam", "kaam", "baat"
    for k in 0..n.saturating_sub(1) {
        if u[k].v == "a" && !u[k].inherent && k + 1 == n - 1 && !u[k + 1].c.is_empty() && u[k + 1].v.is_empty() {
            u[k].v = "aa".into();
        }
    }
    u.iter().map(|x| format!("{}{}", x.c, x.v)).collect()
}

fn is_hindi(c: char) -> bool {
    ('\u{0900}'..='\u{097F}').contains(&c)
}

/// Hindi script in English letters, the rest unchanged.
pub fn hinglish(text: &str) -> String {
    if !text.chars().any(is_hindi) {
        return text.to_string();
    }
    let mut out = String::new();
    let mut run = String::new();
    for c in text.chars() {
        if is_hindi(c) {
            run.push(c);
        } else {
            if !run.is_empty() {
                out.push_str(&word(&run));
                run.clear();
            }
            out.push(c);
        }
    }
    if !run.is_empty() {
        out.push_str(&word(&run));
    }
    // no space before . , ? !
    let mut tidy = String::with_capacity(out.len());
    let chars: Vec<char> = out.replace('।', ".").chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && ".,?!".contains(chars[j]) {
                i = j;
                continue;
            }
        }
        tidy.push(chars[i]);
        i += 1;
    }
    tidy
}

#[cfg(test)]
mod tests {
    include!("hinglish_golden.rs");

    #[test]
    fn same_as_python() {
        for (input, want) in GOLDEN {
            assert_eq!(super::hinglish(input), *want, "input: {input}");
        }
    }
}
