//! Finds English words inside Hindi captions.
//!
//! Lectures in Hindi use the English terms, and the automatic captions spell
//! them in Devanagari: "dependency" becomes "डिपेंडेंसी". Both spellings are cut
//! down to their consonant sounds ("dpndns"), which can be compared. Words with
//! fewer than three consonant sounds are too short to tell apart.

const SHORTEST: usize = 3;

pub fn is_devanagari(word: &str) -> bool {
    word.chars().any(|c| ('\u{900}'..='\u{97f}').contains(&c))
}

/// The consonant sounds of an English or a Devanagari word, or None if there are too few.
pub fn sounds(word: &str) -> Option<String> {
    let raw = if is_devanagari(word) {
        from_devanagari(word)
    } else {
        from_english(word)
    };
    let mut out = String::new();
    for c in raw.chars() {
        // "mm" is one sound, but the two t in "state" are not: a dot stands for
        // the vowel between them.
        if c == '.' || !out.ends_with(c) {
            out.push(c);
        }
    }
    out.retain(|c| c != '.');
    (out.len() >= SHORTEST).then_some(out)
}

/// `english` comes from a stemmed word, so the Devanagari word may go on a little:
/// "moderniz" matches "मॉडर्नाइजेशन".
pub fn same(devanagari: &str, english: &str) -> bool {
    if devanagari == english {
        return true;
    }
    let extra = devanagari.len().abs_diff(english.len());
    let shorter = devanagari.len().min(english.len());
    if shorter < 4 || extra > 2 {
        return false;
    }
    let pairs = || devanagari.bytes().zip(english.bytes());
    // The s in "consumer" is said, and written in Hindi, as a z.
    let alike = pairs().all(|(a, b)| a == b || matches!((a, b), (b's', b'j') | (b'j', b's')));
    // One sound heard differently, in long words only.
    alike || (shorter >= 6 && extra == 0 && pairs().filter(|(a, b)| a != b).count() <= 1)
}

fn from_devanagari(word: &str) -> String {
    const NO_VOWEL: char = '\u{94d}';
    let mut out = String::new();
    let mut chars = word.chars().enumerate().peekable();
    while let Some((i, c)) = chars.next() {
        if c == NO_VOWEL {
            continue;
        }
        out.push(match c {
            'क' | 'ख' | '\u{958}' | '\u{959}' => 'k',
            'ग' | 'घ' | '\u{95a}' => 'g',
            'च' | 'छ' => 'c',
            'ज' | 'झ' | '\u{95b}' => 'j',
            'ट' | 'ठ' | 'त' | 'थ' => 't',
            'ड' | 'ढ' | 'द' | 'ध' | '\u{95c}' | '\u{95d}' => 'd',
            'ण' | 'न' | 'ङ' | 'ञ' | 'ं' | 'ँ' => 'n',
            'प' => 'p',
            'फ' | '\u{95e}' => 'f',
            'ब' | 'भ' => 'b',
            'म' => 'm',
            'र' => 'r',
            'ल' | 'ळ' => 'l',
            'व' => 'v',
            'श' | 'ष' | 'स' => 's',
            'ह' if i == 0 => 'h',
            'य' if i == 0 => 'y',
            // Vowel letters: heard at the start of a word, a gap elsewhere.
            'अ'..='औ' if i == 0 => 'a',
            _ => '.',
        });
        // Two consonants with no sign between them still have a short vowel ("जज").
        if chars.peek().is_some_and(|(_, next)| *next != NO_VOWEL) {
            out.push('.');
        }
    }
    out
}

fn from_english(word: &str) -> String {
    let w: Vec<char> = word
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect();
    let at = |i: usize| w.get(i).copied().unwrap_or(' ');
    let soft = |c: char| matches!(c, 'e' | 'i' | 'y');
    let mut out = String::new();
    let mut i = 0;
    while i < w.len() {
        let rest: String = w[i..].iter().take(4).collect();
        let (sound, used) = if rest.starts_with("tion") || rest.starts_with("sion") {
            ("s.n", 4)
        } else if rest == "ture" || rest == "tur" {
            ("c.r", rest.len())
        } else if rest.starts_with("ph") {
            ("f", 2)
        } else if rest.starts_with("sh") {
            ("s", 2)
        } else if rest.starts_with("ch") {
            ("c", 2)
        } else if rest.starts_with("ck") {
            ("k", 2)
        } else if rest.starts_with("qu") {
            ("k.v", 2)
        } else {
            let sound = match at(i) {
                'c' if soft(at(i + 1)) => "s",
                'c' | 'k' | 'q' => "k",
                'g' if soft(at(i + 1)) => "j",
                'g' => "g",
                'j' | 'z' => "j",
                'x' => "k.s",
                'b' => "b",
                'd' => "d",
                'f' => "f",
                'l' => "l",
                // "m" before a lip sound is written with the same dot as "n" in Hindi.
                'm' if matches!(at(i + 1), 'p' | 'b') => "n",
                'm' => "m",
                'n' => "n",
                'p' => "p",
                'r' => "r",
                's' => "s",
                't' => "t",
                'v' => "v",
                // "w" is a consonant only in front of a vowel.
                'w' if matches!(at(i + 1), 'a' | 'e' | 'i' | 'o' | 'u') => "v",
                'h' if i == 0 => "h",
                'y' if i == 0 => "y",
                'a' | 'e' | 'i' | 'o' | 'u' if i == 0 => "a",
                // An h after a consonant only breathes ("dh"); other gaps are vowels.
                'h' => "",
                _ => ".",
            };
            (sound, 1)
        };
        out.push_str(sound);
        i += used;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::stem;

    fn matches(english: &str, hindi: &str) -> bool {
        match (sounds(hindi), sounds(&stem(english))) {
            (Some(h), Some(e)) => same(&h, &e),
            _ => false,
        }
    }

    #[test]
    fn english_terms_are_found_in_hindi_captions() {
        let missed: Vec<_> = [
            ("dependency", "डिपेंडेंसी"),
            ("modernization", "मॉडर्नाइजेशन"),
            ("globalisation", "ग्लोबलाइजेशन"),
            ("capability", "कैपेबिलिटी"),
            ("development", "डेवलपमेंट"),
            ("migration", "माइग्रेशन"),
            ("market", "मार्केट"),
            ("research", "रिसर्च"),
            ("matrix", "मैट्रिक्स"),
            ("marx", "मार्क्स"),
            ("gandhism", "गांधी"),
            ("rostow", "रोस्टो"),
            ("caste", "कास्ट"),
            ("state", "स्टेट"),
            ("culture", "कल्चर"),
            ("kepler", "केप्लर"),
            ("society", "सोसाइटी"),
            ("stratification", "स्ट्रेटिफिकेशन"),
            ("newton", "न्यूटन"),
            ("consumer", "कंज्यूमर"),
        ]
        .into_iter()
        .filter(|(english, hindi)| !matches(english, hindi))
        .map(|(english, hindi)| {
            (
                english,
                stem(english),
                sounds(&stem(english)),
                sounds(hindi),
            )
        })
        .collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }

    #[test]
    fn other_words_do_not_match() {
        for (english, hindi) in [
            ("market", "मतलब"),
            ("caste", "क्लास"),
            ("development", "डिपेंडेंसी"),
            ("research", "रिश्ता"),
            ("state", "समाज"),
            ("matrix", "मार्केट"),
        ] {
            assert!(!matches(english, hindi), "{english} and {hindi}");
        }
        assert_eq!(sounds("jati"), None, "two consonants are too few");
    }
}
