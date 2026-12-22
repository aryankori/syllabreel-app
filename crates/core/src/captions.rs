//! YouTube's json3 caption format, cut down to timed text.

use serde::{Deserialize, Serialize};

use crate::Result;

/// Captions of one video as short pieces of text with their start in seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Captions {
    pub lines: Vec<(u32, String)>,
}

/// Pieces are joined up to this length, which is fine enough for timestamps.
const PIECE_SECONDS: u32 = 10;

#[derive(Deserialize)]
struct Json3 {
    #[serde(default)]
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(default, rename = "tStartMs")]
    start: u64,
    #[serde(default)]
    segs: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    #[serde(default)]
    utf8: String,
}

impl Captions {
    pub fn from_json3(body: &str) -> Result<Self> {
        let parsed: Json3 = serde_json::from_str(body)?;
        let mut lines: Vec<(u32, String)> = Vec::new();
        for event in parsed.events {
            let text: String = event.segs.iter().map(|s| s.utf8.as_str()).collect();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            let start = (event.start / 1000) as u32;
            match lines.last_mut() {
                Some((from, piece)) if start < *from + PIECE_SECONDS => {
                    piece.push(' ');
                    piece.push_str(&text);
                }
                _ => lines.push((start, text)),
            }
        }
        Ok(Captions { lines })
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json3_becomes_timed_text() {
        let body = r#"{"events":[
            {"tStartMs":0,"dDurationMs":9000,"id":1},
            {"tStartMs":1500,"segs":[{"utf8":"the kepler"},{"utf8":" system"}]},
            {"tStartMs":3000,"aAppend":1,"segs":[{"utf8":"\n"}]},
            {"tStartMs":4000,"segs":[{"utf8":"is old"}]},
            {"tStartMs":15000,"segs":[{"utf8":"next"}]}]}"#;
        let captions = Captions::from_json3(body).unwrap();
        assert_eq!(
            captions.lines,
            [
                (1, "the kepler system is old".to_string()),
                (15, "next".to_string())
            ]
        );
    }
}
