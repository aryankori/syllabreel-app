//! How much a channel is trusted before anything else is known about it.
//! The list is plain data in `trusted_channels.json` and easy to extend.

use std::sync::LazyLock;

use serde::Deserialize;

use crate::Video;

#[derive(Deserialize)]
struct List {
    /// Universities, institutes and official bodies.
    institution: Vec<String>,
    /// Teaching channels with a long record.
    educator: Vec<String>,
}

static LIST: LazyLock<List> = LazyLock::new(|| {
    serde_json::from_str(include_str!("trusted_channels.json"))
        .expect("trusted_channels.json is valid")
});

/// 1.0 for an institution, 0.75 for a known educator, 0.4 for everybody else.
pub fn trust(video: &Video) -> f64 {
    let channel = format!(" {} ", crate::text::words(&video.channel).join(" "));
    let listed = |names: &[String]| {
        names
            .iter()
            .any(|name| channel.contains(&format!(" {name} ")))
    };
    if listed(&LIST.institution) {
        1.0
    } else if listed(&LIST.educator) {
        0.75
    } else {
        0.4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(name: &str) -> f64 {
        trust(&Video {
            channel: name.into(),
            ..Default::default()
        })
    }

    #[test]
    fn names_match_as_whole_words() {
        assert_eq!(channel("NPTEL IIT Guwahati"), 1.0);
        assert_eq!(channel("MIT OpenCourseWare"), 1.0);
        assert_eq!(channel("StudyIQ IAS"), 0.75);
        assert_eq!(channel("CrashCourse"), 0.75);
        // "ted" must not match inside "wanted".
        assert_eq!(channel("Most Wanted Tricks"), 0.4);
    }

    #[test]
    fn every_listed_name_can_match() {
        for name in LIST.institution.iter().chain(&LIST.educator) {
            assert_eq!(
                *name,
                crate::text::words(name).join(" "),
                "write this name in lower case without punctuation"
            );
        }
    }
}
