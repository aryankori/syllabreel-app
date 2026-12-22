//! The data that moves through the pipeline. The topic list is the file a
//! person checks before any search runs, so its shape is kept small and stable.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A syllabus after parsing: the course name and its topics in course order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Syllabus {
    /// Course name, used to give short topics some context in the search.
    #[serde(default)]
    pub course: String,
    pub topics: Vec<Topic>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Topic {
    /// Short name of the topic, in the syllabus's own words.
    pub title: String,
    /// The parts that a good video should cover. Empty means the title is all there is.
    #[serde(default)]
    pub subtopics: Vec<String>,
    /// Session, week or unit numbers from the syllabus, for example "11-12".
    #[serde(default)]
    pub sessions: String,
    /// How many sessions the course gives this topic. Longer topics are kept first when time is short.
    #[serde(default = "one")]
    pub weight: u32,
    /// The syllabus marks this topic as important.
    #[serde(default)]
    pub important: bool,
}

fn one() -> u32 {
    1
}

impl Topic {
    pub fn new(title: impl Into<String>) -> Self {
        Topic {
            title: title.into(),
            weight: 1,
            ..Default::default()
        }
    }

    /// The phrases to look for in captions: the subtopics, or the title if there are none.
    pub fn parts(&self) -> Vec<&str> {
        if self.subtopics.is_empty() {
            vec![self.title.as_str()]
        } else {
            self.subtopics.iter().map(String::as_str).collect()
        }
    }
}

/// One video with the facts that were checked for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub channel: String,
    #[serde(default)]
    pub channel_id: String,
    pub seconds: u32,
    #[serde(default)]
    pub views: Option<u64>,
    #[serde(default)]
    pub likes: Option<u64>,
    /// Upload date as YYYY-MM-DD.
    #[serde(default)]
    pub uploaded: Option<String>,
    /// Spoken language code, for example "en" or "hi".
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub live: bool,
}

impl Video {
    pub fn url(&self) -> String {
        format!("https://youtu.be/{}", self.id)
    }

    pub fn url_at(&self, seconds: u32) -> String {
        if seconds == 0 {
            self.url()
        } else {
            format!("https://youtu.be/{}?t={seconds}", self.id)
        }
    }
}

/// What the captions say about one topic.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Coverage {
    /// 0 to 1. How much of the topic the captions cover.
    pub score: f64,
    /// Where the topic first gets real attention, in seconds.
    pub starts_at: u32,
    /// Subtopics that the captions never mention.
    pub missing: Vec<String>,
}

/// One video scored for one topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    pub video: Video,
    /// 0 to 1. The value the list is sorted by.
    pub score: f64,
    /// None means there were no usable captions, so coverage is not checked.
    pub coverage: Option<Coverage>,
}

/// The choice for one topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pick {
    pub topic: Topic,
    /// None means nothing good enough was found.
    pub main: Option<Candidate>,
    pub backup: Option<Candidate>,
    /// Set when an earlier topic already uses the same video: the index of that
    /// topic (starting at 0). The video is then counted once, not twice.
    #[serde(default)]
    pub shared_with: Option<usize>,
}

/// How the time works out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Totals {
    /// Whole list at normal speed, in seconds.
    pub seconds_1x: u32,
    pub seconds_1_25x: u32,
    pub seconds_1_5x: u32,
    pub seconds_2x: u32,
    /// Days that can be used, from the start date to the day before the exam.
    pub days: u32,
    /// Seconds available over those days.
    pub available: u32,
    /// Seconds the plan uses, at the chosen speed.
    pub planned: u32,
}

/// One stretch of watching inside a day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Slot {
    /// Index of the topic in the pick list, starting at 0.
    pub topic: usize,
    pub video_id: String,
    /// Position in the video, in seconds at normal speed.
    pub from: u32,
    pub to: u32,
    /// Seconds on the clock at the chosen speed.
    pub clock_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Day {
    /// YYYY-MM-DD
    pub date: String,
    pub slots: Vec<Slot>,
}

/// The finished result. This is what the JSON output holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    pub course: String,
    pub exam: String,
    pub hours_per_day: f64,
    pub speed: f64,
    pub picks: Vec<Pick>,
    /// Topic indexes left out of the day plan because the time does not fit.
    pub optional: Vec<usize>,
    /// Topic indexes whose main video was changed to a shorter one to save time.
    pub shortened: Vec<usize>,
    pub totals: Totals,
    pub days: Vec<Day>,
}
