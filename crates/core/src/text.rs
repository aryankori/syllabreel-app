//! Small text helpers: tokens, a light stemmer and fuzzy matching.

const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "basic",
    "be",
    "been",
    "but",
    "by",
    "can",
    "case",
    "concept",
    "concepts",
    "do",
    "does",
    "for",
    "from",
    "has",
    "have",
    "how",
    "i",
    "if",
    "in",
    "including",
    "into",
    "introduction",
    "is",
    "it",
    "its",
    "meaning",
    "of",
    "on",
    "or",
    "our",
    "over",
    "overview",
    "role",
    "roles",
    "so",
    "study",
    "such",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "to",
    "two",
    "understanding",
    "use",
    "using",
    "various",
    "versus",
    "very",
    "view",
    "vs",
    "was",
    "we",
    "were",
    "what",
    "when",
    "which",
    "who",
    "whom",
    "why",
    "will",
    "with",
    "you",
];

/// Lowercase words with punctuation removed. "Porter's" becomes "porter",
/// "X-RAY" becomes "xray" and "3Ds" stays "3ds".
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\u{2013}' | '\u{2014}' | ',' | ';' | ':' | '(' | ')' | '&'
            )
    }) {
        let lower = raw.to_lowercase();
        let lower = lower.trim_end_matches("'s").trim_end_matches("\u{2019}s");
        // An acronym written with hyphens is one word, a hyphenated phrase is several.
        let short_parts = lower
            .split('-')
            .any(|p| p.len() == 1 && p.starts_with(char::is_alphabetic));
        let pieces: Vec<&str> = if short_parts {
            vec![lower]
        } else {
            lower.split('-').collect()
        };
        for piece in pieces {
            let word: String = piece.chars().filter(|c| c.is_alphanumeric()).collect();
            if !word.is_empty() {
                out.push(word);
            }
        }
    }
    out
}

/// Words that carry meaning, stemmed.
pub fn terms(text: &str) -> Vec<String> {
    words(text)
        .into_iter()
        .filter(|w| !STOPWORDS.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect()
}

/// A light English stemmer. It only has to map the forms of one word to the same
/// string ("measuring", "measures", "measured"), not to find a dictionary root.
pub fn stem(word: &str) -> String {
    if word.len() < 4 || !word.is_ascii() || word.chars().any(|c| c.is_ascii_digit()) {
        return word.to_string();
    }
    // "Marxist", "Marxism" and "Marx", "Gandhian" and "Gandhi" belong together,
    // but "socialism" is not "social".
    let person = ["isms", "ism", "ists", "ist", "ians", "ian"]
        .iter()
        .find_map(|s| word.strip_suffix(s))
        .filter(|b| b.len() >= 4);
    let mut w = match person {
        Some(base) if base.ends_with("al") => return format!("{base}ism"),
        Some(base) => base.to_string(),
        None => word
            .strip_suffix('i')
            .filter(|b| b.len() >= 4)
            .unwrap_or(word)
            .to_string(),
    };
    for (suffix, replacement) in [
        ("isations", "iz"),
        ("izations", "iz"),
        ("isation", "iz"),
        ("ization", "iz"),
        ("ising", "iz"),
        ("izing", "iz"),
        ("ised", "iz"),
        ("ized", "iz"),
        ("ises", "iz"),
        ("izes", "iz"),
        ("ise", "iz"),
        ("ize", "iz"),
        ("ysing", "ys"),
        ("yzing", "ys"),
        ("ysis", "ys"),
        ("yses", "ys"),
        ("yse", "ys"),
        ("yze", "ys"),
        ("ments", "ment"),
        ("ies", "y"),
        ("ied", "y"),
        ("sses", "ss"),
        ("ing", ""),
        ("edly", ""),
        ("ed", ""),
        ("ly", ""),
        ("es", ""),
        ("s", ""),
        ("e", ""),
    ] {
        if let Some(base) = w.strip_suffix(suffix) {
            let ends_in_ss = suffix == "s" && base.ends_with('s');
            if base.len() >= 3 && !ends_in_ss {
                w = format!("{base}{replacement}");
                break;
            }
        }
    }
    // "planning" -> "plann" -> "plan"
    let b = w.as_bytes();
    if b.len() > 4 && b[b.len() - 1] == b[b.len() - 2] && !matches!(b[b.len() - 1], b's' | b'l') {
        w.pop();
    }
    w
}

/// True when two words are the same apart from a small spelling slip. Automatic
/// captions often misspell names ("Rostow" as "Rosto"), so long words get some slack.
pub fn close(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let shorter = a.len().min(b.len());
    let allowed = match shorter {
        0..=4 => return false,
        5..=8 => 1,
        _ => 2,
    };
    if a.len().abs_diff(b.len()) > allowed || a[0] != b[0] {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { diagonal } else { diagonal + 1 };
            diagonal = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()] <= allowed
}

/// h:mm:ss or m:ss, the way YouTube shows a length.
pub fn clock(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "3 h 05 min", for totals.
pub fn hours(seconds: u32) -> String {
    let minutes = (seconds + 30) / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    }
}

/// Seconds on the clock when `seconds` of video play at `speed`.
pub fn at_speed(seconds: u32, speed: f64) -> u32 {
    (f64::from(seconds) / speed).ceil() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_forms_share_a_stem() {
        for group in [
            &["measure", "measures", "measured", "measuring"][..],
            &["analyse", "analysing", "analysis", "analyze", "analyzing"],
            &["theory", "theories"],
            &["market", "markets", "marketing"],
            &["globalisation", "globalization"],
            &["plan", "planning", "planned", "plans"],
            &["marx", "marxism", "marxist", "marxists"],
            &["gandhi", "gandhian", "gandhism"],
            &["keynes", "keynesian"],
            &["capitalism", "capitalist"],
        ] {
            let stems: std::collections::BTreeSet<_> = group.iter().map(|w| stem(w)).collect();
            assert_eq!(stems.len(), 1, "{group:?} gave {stems:?}");
        }
    }

    #[test]
    fn unrelated_words_stay_apart() {
        assert_ne!(stem("class"), stem("clash"));
        assert_ne!(stem("socialism"), stem("social"));
        assert_ne!(stem("caste"), stem("case"));
        assert!(!close("caste", "haste"));
        assert!(!close("sen", "son"));
    }

    #[test]
    fn caption_misspellings_match() {
        assert!(close("rostow", "rosto"));
        assert!(close("ethnocentrism", "ethnosentrism"));
        assert!(close("fibonacci", "fibonaci"));
        assert!(!close("dependency", "tendency"));
    }

    #[test]
    fn words_handle_possessives_and_acronyms() {
        assert_eq!(words("Porter\u{2019}s 5 Forces"), ["porter", "5", "forces"]);
        assert_eq!(words("X-RAY and 3Ds"), ["xray", "and", "3ds"]);
        assert_eq!(words("Two-Stroke Engine"), ["two", "stroke", "engine"]);
        assert_eq!(words("Iron & Zinc/Copper"), ["iron", "zinc", "copper"]);
    }

    #[test]
    fn times_read_well() {
        assert_eq!(clock(59), "0:59");
        assert_eq!(clock(3_864), "1:04:24");
        assert_eq!(hours(3_540), "59 min");
        assert_eq!(hours(11_100), "3 h 05 min");
        assert_eq!(at_speed(900, 1.5), 600);
    }
}
