//! Checks from the captions whether a video really teaches a topic.
//!
//! The captions are cut into overlapping one-minute windows. Breadth asks how
//! many of the topic's parts come up at all. Depth asks how much of the video
//! is about the topic, by BM25 score per window. The first window with sustained
//! attention gives the timestamp to start from.

use std::collections::{HashMap, HashSet};

use crate::{
    Coverage, Topic,
    captions::Captions,
    phonetic,
    text::{close, terms},
};

const WINDOW: u32 = 60;
const STEP: u32 = 30;
const K1: f64 = 1.2;
const B: f64 = 0.75;
/// A part counts as covered when at least this share of its words comes up within one window.
const PART_HIT: f64 = 0.5;

struct Window {
    start: u32,
    counts: HashMap<String, u32>,
    length: u32,
}

/// The captions of one video, ready to be scored.
pub struct Transcript {
    windows: Vec<Window>,
    /// Every word, with its consonant sounds if it is written in Devanagari.
    vocabulary: Vec<(String, Option<String>)>,
    hindi: bool,
}

impl Transcript {
    pub fn new(captions: &Captions) -> Self {
        let pieces: Vec<(u32, Vec<String>)> = captions
            .lines
            .iter()
            .map(|(at, text)| (*at, terms(text)))
            .collect();
        let words: HashSet<&String> = pieces.iter().flat_map(|(_, words)| words).collect();
        let hindi = words.iter().filter(|w| phonetic::is_devanagari(w)).count() * 2 > words.len();
        let vocabulary = words
            .into_iter()
            .map(|w| {
                (
                    w.clone(),
                    if phonetic::is_devanagari(w) {
                        phonetic::sounds(w)
                    } else {
                        None
                    },
                )
            })
            .collect();
        let end = pieces.last().map_or(0, |(at, _)| *at);
        let mut windows = Vec::new();
        let mut start = pieces.first().map_or(0, |(at, _)| *at);
        while start <= end {
            let mut window = Window {
                start,
                counts: HashMap::new(),
                length: 0,
            };
            let from = pieces.partition_point(|(at, _)| *at < start);
            for word in pieces[from..]
                .iter()
                .take_while(|(at, _)| *at < start + WINDOW)
                .flat_map(|(_, words)| words)
            {
                *window.counts.entry(word.clone()).or_default() += 1;
                window.length += 1;
            }
            if window.length > 0 {
                windows.push(window);
            }
            start += STEP;
        }
        Transcript {
            windows,
            vocabulary,
            hindi,
        }
    }

    /// The forms a topic word takes in these captions.
    fn forms(&self, word: &str) -> Vec<&str> {
        let sounds = phonetic::sounds(word);
        self.vocabulary
            .iter()
            .filter(|(seen, heard)| match (heard, &sounds) {
                (Some(heard), Some(sounds)) => phonetic::same(heard, sounds),
                _ => close(seen, word),
            })
            .map(|(seen, _)| seen.as_str())
            .collect()
    }

    /// False for words too short to be found by sound in Hindi captions.
    fn can_hear(&self, word: &str) -> bool {
        !self.hindi || phonetic::sounds(word).is_some()
    }

    /// How many of the given words come up at all. Used to see whether a video
    /// belongs to the course.
    pub fn known_words(&self, words: &[String]) -> usize {
        words.iter().filter(|w| !self.forms(w).is_empty()).count()
    }
}

/// How rare each word is over all captions of a run. Common words count for less.
pub struct Corpus {
    documents: f64,
    average_length: f64,
    frequency: HashMap<String, u32>,
}

impl Corpus {
    pub fn new<'a>(transcripts: impl IntoIterator<Item = &'a Transcript>) -> Self {
        let (mut documents, mut words) = (0u32, 0u32);
        let mut frequency: HashMap<String, u32> = HashMap::new();
        for window in transcripts.into_iter().flat_map(|t| &t.windows) {
            documents += 1;
            words += window.length;
            for word in window.counts.keys() {
                *frequency.entry(word.clone()).or_default() += 1;
            }
        }
        Corpus {
            documents: f64::from(documents),
            average_length: f64::from(words) / f64::from(documents.max(1)),
            frequency,
        }
    }

    fn weight(&self, word: &str) -> f64 {
        // A word that nobody says ("hydrometeorology") must not outweigh the ones people do say.
        let Some(found) = self.frequency.get(word).copied().map(f64::from) else {
            return 2.0;
        };
        (1.0 + (self.documents - found + 0.5) / (found + 0.5))
            .ln()
            .clamp(0.2, 4.0)
    }
}

/// None when the captions cannot be judged: there are none, or every topic word
/// is too short to be recognised in Hindi.
pub fn score(topic: &Topic, transcript: &Transcript, corpus: &Corpus) -> Option<Coverage> {
    // Every topic word with its weight and the forms it takes in these captions.
    let mut forms: HashMap<String, (f64, Vec<&str>)> = HashMap::new();
    let parts: Vec<(&str, Vec<String>)> = topic
        .parts()
        .into_iter()
        .map(|part| {
            let mut words: Vec<String> = terms(part)
                .into_iter()
                .filter(|w| transcript.can_hear(w))
                .collect();
            words.sort();
            words.dedup();
            (part, words)
        })
        .filter(|(_, words)| !words.is_empty())
        .collect();
    if parts.is_empty() || transcript.windows.is_empty() {
        return None;
    }
    for word in parts.iter().flat_map(|(_, words)| words) {
        forms
            .entry(word.clone())
            .or_insert_with(|| (corpus.weight(word), transcript.forms(word)));
    }
    let count = |window: &Window, word: &str| -> u32 {
        forms[word]
            .1
            .iter()
            .filter_map(|form| window.counts.get(*form))
            .sum()
    };

    let mut breadth = 0.0;
    let mut missing = Vec::new();
    let mut part_weights = 0.0;
    for (name, words) in &parts {
        let whole: f64 = words.iter().map(|w| forms[w].0).sum();
        part_weights += whole;
        let best = transcript
            .windows
            .iter()
            .map(|window| {
                words
                    .iter()
                    .filter(|w| count(window, w) > 0)
                    .map(|w| forms[w].0)
                    .sum::<f64>()
                    / whole
            })
            .fold(0.0, f64::max);
        breadth += best;
        if best < PART_HIT {
            missing.push((*name).to_string());
        }
    }
    breadth /= parts.len() as f64;

    // BM25 of every window against all words of the topic.
    let relevance: Vec<f64> = transcript
        .windows
        .iter()
        .map(|window| {
            let norm =
                K1 * (1.0 - B + B * f64::from(window.length) / corpus.average_length.max(1.0));
            forms
                .iter()
                .map(|(word, (weight, _))| {
                    let found = f64::from(count(window, word));
                    weight * found * (K1 + 1.0) / (found + norm)
                })
                .sum()
        })
        .collect();
    // On topic: at least half of what an average part would score if each word came up once.
    let bar = 0.5 * part_weights / parts.len() as f64;
    let on_topic = relevance.iter().filter(|r| **r >= bar).count() as f64 / relevance.len() as f64;
    let depth = (on_topic / 0.5).min(1.0);

    Some(Coverage {
        score: 0.6 * breadth + 0.4 * depth,
        starts_at: start_of_attention(&transcript.windows, &relevance),
        missing,
    })
}

/// The first place where three windows in a row (two minutes) reach half of the
/// best such stretch. A mention in the greeting does not count.
fn start_of_attention(windows: &[Window], relevance: &[f64]) -> u32 {
    let stretch = |i: usize| {
        let slice = &relevance[i..relevance.len().min(i + 3)];
        slice.iter().sum::<f64>() / slice.len() as f64
    };
    let best = (0..relevance.len()).map(stretch).fold(0.0, f64::max);
    if best <= 0.0 {
        return 0;
    }
    let at = (0..relevance.len())
        .find(|i| stretch(*i) >= best / 2.0)
        .map_or(0, |i| windows[i].start);
    if at < WINDOW { 0 } else { at }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One caption line every ten seconds.
    fn transcript(minutes: &[&str]) -> Transcript {
        let lines = minutes
            .iter()
            .enumerate()
            .flat_map(|(m, text)| {
                (0..6).map(move |i| (m as u32 * 60 + i * 10, (*text).to_string()))
            })
            .collect();
        Transcript::new(&Captions { lines })
    }

    fn solar() -> Topic {
        Topic {
            subtopics: vec![
                "Kepler System".into(),
                "Solar Eclipse".into(),
                "Comets & Moon".into(),
            ],
            ..Topic::new("Solar System in Brief")
        }
    }

    #[test]
    fn a_lecture_on_the_topic_beats_a_passing_mention() {
        let lecture = transcript(&[
            "the kepler system in orbits",
            "eclipsed solar and solar eclipse",
            "comets and moon compared",
            "solar eclipse again",
        ]);
        let filler = "today we cook rice and lentils for dinner";
        let mention = transcript(&[
            "the kepler system once",
            filler,
            filler,
            filler,
            filler,
            filler,
            filler,
            filler,
        ]);
        let corpus = Corpus::new([&lecture, &mention]);
        let (a, b) = (
            score(&solar(), &lecture, &corpus).unwrap(),
            score(&solar(), &mention, &corpus).unwrap(),
        );
        assert!(a.score > 0.9, "{a:?}");
        assert!(a.missing.is_empty(), "{a:?}");
        assert!(b.score < 0.55, "{b:?}");
        assert_eq!(b.missing, ["Solar Eclipse", "Comets & Moon"]);
    }

    #[test]
    fn the_start_skips_a_long_intro() {
        let filler = "welcome friends please like share subscribe";
        let video = transcript(&[
            filler,
            filler,
            filler,
            filler,
            filler,
            "kepler system solar eclipse",
            "comets moon kepler solar",
            "kepler solar eclipse",
        ]);
        let corpus = Corpus::new([&video]);
        let at = score(&solar(), &video, &corpus).unwrap().starts_at;
        assert!((210..=300).contains(&at), "started at {at}");
    }

    #[test]
    fn misspelled_names_still_count() {
        let video = transcript(&[
            "rosto stages of economic growth",
            "rosto said growth has five stages",
        ]);
        let topic = Topic {
            subtopics: vec!["Rostow".into()],
            ..Topic::new("Modernization theory")
        };
        assert!(
            score(&topic, &video, &Corpus::new([&video]))
                .unwrap()
                .missing
                .is_empty()
        );
    }

    #[test]
    fn no_captions_means_no_verdict() {
        let empty = Transcript::new(&Captions::default());
        assert_eq!(score(&solar(), &empty, &Corpus::new([&empty])), None);
    }

    #[test]
    fn hindi_captions_are_checked_by_sound() {
        let video = transcript(&[
            "\u{915}\u{947}\u{92a}\u{94d}\u{932}\u{930} \u{938}\u{93f}\u{938}\u{94d}\u{91f}\u{92e} \u{915}\u{94d}\u{92f}\u{93e} \u{939}\u{948}",
            "\u{90f}\u{915}\u{94d}\u{932}\u{93f}\u{92a}\u{94d}\u{938} \u{938}\u{94b}\u{932}\u{930}",
        ]);
        let c = score(&solar(), &video, &Corpus::new([&video])).unwrap();
        // "Moon" is too short to be heard, so only "Comets" can be missing from that part.
        assert_eq!(c.missing, ["Comets & Moon"], "{c:?}");
        assert!(c.score > 0.6, "{c:?}");
    }
}
