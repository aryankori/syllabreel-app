//! Scores videos for a topic, picks one and a backup, and removes duplicates.

use chrono::NaiveDate;

use crate::{
    Candidate, Coverage, Pick, Topic, Video,
    text::{close, terms, words},
    trust::trust,
};

/// Limits and preferences for one run.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Languages the viewer understands, best first.
    pub languages: Vec<String>,
    pub min_seconds: u32,
    pub max_seconds: u32,
    pub min_views: u64,
    /// The length a video for one topic should have, from the time there is.
    pub target_seconds: u32,
    pub today: NaiveDate,
}

impl Rules {
    pub fn new(today: NaiveDate) -> Self {
        Rules {
            languages: vec!["en".into()],
            min_seconds: 120,
            max_seconds: 75 * 60,
            min_views: 1_000,
            target_seconds: 15 * 60,
            today,
        }
    }

    /// Sets the wished length so that one video per topic fills the time, within
    /// 6 to 40 minutes.
    pub fn fit(&mut self, available_seconds: u32, topics: usize) {
        self.target_seconds = (available_seconds / topics.max(1) as u32).clamp(6 * 60, 40 * 60);
    }
}

/// A pick needs at least this score, and this coverage when captions exist.
const MIN_SCORE: f64 = 0.35;
const MIN_COVERAGE: f64 = 0.4;
/// A video without captions can be about anything, for example a war game for
/// "Shotgun Sequencing" in biology, so it needs more.
const MIN_SCORE_UNCHECKED: f64 = 0.5;
/// An earlier pick is used again when it covers a later topic at least this well.
const SHARE_COVERAGE: f64 = 0.75;

/// False for live streams, shorts, marathons and videos hardly anybody watched.
pub fn allowed(video: &Video, rules: &Rules) -> bool {
    // University channels have few viewers, but not next to none.
    let floor = if trust(video) > 0.5 {
        rules.min_views / 10
    } else {
        rules.min_views
    };
    !video.live
        && (rules.min_seconds..=rules.max_seconds).contains(&video.seconds)
        && video.views.is_none_or(|v| v >= floor)
}

/// 0 to 1: how much of the topic, or of its best parts, is in the video title.
pub fn title_match(topic: &Topic, video: &Video) -> f64 {
    let title = terms(&video.title);
    let share = |text: &str| {
        let wanted = terms(text);
        let found = wanted
            .iter()
            .filter(|w| title.iter().any(|t| close(t, w)))
            .count();
        if wanted.is_empty() {
            0.0
        } else {
            found as f64 / wanted.len() as f64
        }
    };
    let mut parts: Vec<f64> = topic.subtopics.iter().map(|p| share(p)).collect();
    parts.sort_by(|a, b| b.total_cmp(a));
    parts.truncate(2);
    let parts = if parts.is_empty() {
        0.0
    } else {
        parts.iter().sum::<f64>() / parts.len() as f64
    };
    share(&topic.title).max(parts)
}

/// Order for the shortlist, before details and captions are fetched.
pub fn first_look(topic: &Topic, video: &Video, position: usize, rules: &Rules) -> f64 {
    let place = 1.0 / (1.0 + position as f64 / 4.0);
    let score = 0.45 * title_match(topic, video)
        + 0.2 * trust(video)
        + 0.2 * length_fit(video.seconds, rules)
        + 0.15 * place;
    if speaks(video, rules) {
        score
    } else {
        score * 0.5
    }
}

/// `context` is 0 to 1: how much the video sounds like the rest of the course. It
/// keeps a film about the planet out of "Mercury in Water".
pub fn candidate(
    topic: &Topic,
    video: &Video,
    coverage: Option<Coverage>,
    context: f64,
    rules: &Rules,
) -> Candidate {
    let title = title_match(topic, video);
    // Without captions the title is the only hint, and it counts for half.
    let covered = coverage.as_ref().map_or(0.5 * title, |c| c.score);
    let score = 0.40 * covered
        + 0.17 * title
        + 0.12 * trust(video)
        + 0.16 * length_fit(video.seconds, rules)
        + 0.10 * popularity(video, rules)
        + 0.05 * approval(video);
    let score = score * (0.6 + 0.4 * context.clamp(0.0, 1.0));
    let score = if speaks(video, rules) {
        score
    } else {
        score * 0.6
    };
    Candidate {
        video: video.clone(),
        score,
        coverage,
    }
}

/// 1 near the wished length. Longer videos lose in proportion to the extra time.
fn length_fit(seconds: u32, rules: &Rules) -> f64 {
    let ratio = f64::from(seconds) / f64::from(rules.target_seconds);
    if ratio > 1.3 {
        1.3 / ratio
    } else {
        (ratio / 0.35).min(1.0)
    }
}

/// Views per year on a log scale: a million a year is 1, a thousand is 0.5.
fn popularity(video: &Video, rules: &Rules) -> f64 {
    let Some(views) = video.views else { return 0.3 };
    let age_days = video
        .uploaded
        .as_deref()
        .and_then(|d| d.parse::<NaiveDate>().ok())
        .map_or(1_095, |d| (rules.today - d).num_days());
    let years = (age_days as f64 / 365.0).max(0.25);
    ((views as f64 / years).max(1.0).log10() / 6.0).min(1.0)
}

/// Likes per view; 4 percent or more is full marks. Hidden likes count as average.
fn approval(video: &Video) -> f64 {
    match (video.likes, video.views) {
        (Some(likes), Some(views)) if views > 0 => (likes as f64 / views as f64 / 0.04).min(1.0),
        _ => 0.5,
    }
}

/// Many Indian lectures carry no language tag but say "in Hindi" in the title.
fn speaks(video: &Video, rules: &Rules) -> bool {
    let names = [
        ("hindi", "hi"),
        ("tamil", "ta"),
        ("telugu", "te"),
        ("urdu", "ur"),
        ("bangla", "bn"),
        ("bengali", "bn"),
        ("marathi", "mr"),
    ];
    let title = words(&video.title);
    let foreign_script = video
        .title
        .chars()
        .filter(|c| c.is_alphabetic() && !c.is_ascii())
        .count()
        * 3
        > video.title.chars().count();
    let known = |code: &str| rules.languages.iter().any(|l| l == code);
    if names
        .iter()
        .any(|(name, code)| title.iter().any(|w| w == name) && !known(code))
    {
        return false;
    }
    match video.language.as_deref() {
        Some(tag) => known(tag.split('-').next().unwrap_or(tag)),
        None => !foreign_script,
    }
}

fn good(c: &Candidate) -> bool {
    match &c.coverage {
        Some(v) => c.score >= MIN_SCORE && v.score >= MIN_COVERAGE,
        None => c.score >= MIN_SCORE_UNCHECKED,
    }
}

/// Picks for all topics in course order. `cover` scores a video that was found
/// for one topic against another topic.
pub fn choose(
    topics: &[Topic],
    mut found: Vec<Vec<Candidate>>,
    cover: impl Fn(&Topic, &Video) -> Option<Candidate>,
) -> Vec<Pick> {
    let mut picks: Vec<Pick> = Vec::new();
    for (topic, candidates) in topics.iter().zip(&mut found) {
        candidates.retain(good);
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        let best = candidates.first();
        // One long lecture can cover several topics. It is then watched once.
        let best_coverage = best
            .and_then(|c| c.coverage.as_ref())
            .map_or(0.0, |c| c.score);
        let used = |id: &str| {
            picks.iter().position(|p| {
                p.shared_with.is_none() && p.main.as_ref().is_some_and(|m| m.video.id == id)
            })
        };
        let same = best.and_then(|b| Some((used(&b.video.id)?, b.clone())));
        let shared = same.or_else(|| {
            picks
                .iter()
                .enumerate()
                .filter(|(_, p)| p.shared_with.is_none())
                .filter_map(|(i, p)| Some((i, cover(topic, &p.main.as_ref()?.video)?)))
                // A video made for this very topic beats a general one seen before.
                .filter(|(_, c)| {
                    let covered = c.coverage.as_ref().map_or(0.0, |v| v.score);
                    covered >= SHARE_COVERAGE
                        && covered >= best_coverage - 0.05
                        && c.score >= best.map_or(0.0, |b| b.score) - 0.03
                })
                .max_by(|(_, a), (_, b)| a.score.total_cmp(&b.score))
        });
        let (shared_with, main) = match shared {
            Some((i, candidate)) => (Some(i), Some(candidate)),
            None => (None, best.cloned()),
        };
        let backup = main.as_ref().and_then(|main| backup_for(main, candidates));
        picks.push(Pick {
            topic: topic.clone(),
            main,
            backup,
            shared_with,
        });
    }
    picks
}

/// The next best video, with a bonus for covering what the main one leaves out.
fn backup_for(main: &Candidate, candidates: &[Candidate]) -> Option<Candidate> {
    let missing = main.coverage.as_ref().map_or(&[][..], |c| &c.missing);
    let bonus = |c: &Candidate| {
        let filled = c.coverage.as_ref().map_or(0, |v| {
            missing.iter().filter(|m| !v.missing.contains(m)).count()
        });
        if missing.is_empty() {
            0.0
        } else {
            0.15 * filled as f64 / missing.len() as f64
        }
    };
    candidates
        .iter()
        .filter(|c| c.video.id != main.video.id)
        .max_by(|a, b| (a.score + bonus(a)).total_cmp(&(b.score + bonus(b))))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules::new("2026-12-22".parse().unwrap())
    }

    fn video(id: &str, title: &str, minutes: u32) -> Video {
        Video {
            id: id.into(),
            title: title.into(),
            seconds: minutes * 60,
            views: Some(10_000),
            likes: Some(300),
            uploaded: Some("2023-01-01".into()),
            language: Some("en".into()),
            ..Default::default()
        }
    }

    fn covered(score: f64, missing: &[&str]) -> Option<Coverage> {
        Some(Coverage {
            score,
            starts_at: 0,
            missing: missing.iter().map(|m| (*m).to_string()).collect(),
        })
    }

    #[test]
    fn captions_beat_a_good_title() {
        let topic = Topic::new("Dependency theory");
        let promise = candidate(
            &topic,
            &video("a", "Dependency theory", 12),
            covered(0.1, &[]),
            1.0,
            &rules(),
        );
        let lecture = candidate(
            &topic,
            &video("b", "Frank and underdevelopment", 12),
            covered(0.9, &[]),
            1.0,
            &rules(),
        );
        assert!(lecture.score > promise.score);
    }

    #[test]
    fn marathons_shorts_and_live_streams_are_out() {
        let r = rules();
        assert!(allowed(&video("a", "t", 20), &r));
        assert!(!allowed(&video("a", "t", 90), &r));
        assert!(!allowed(&video("a", "t", 1), &r));
        assert!(!allowed(
            &Video {
                live: true,
                ..video("a", "t", 20)
            },
            &r
        ));
        assert!(!allowed(
            &Video {
                views: Some(20),
                ..video("a", "t", 20)
            },
            &r
        ));
        // A university lecture may have few views, but not next to none.
        let lecture = |views| Video {
            views: Some(views),
            channel: "NPTEL IIT Guwahati".into(),
            ..video("a", "t", 20)
        };
        assert!(allowed(&lecture(200), &r));
        assert!(!allowed(&lecture(20), &r));
    }

    #[test]
    fn other_languages_rank_lower() {
        let topic = Topic::new("Periodic Table");
        let r = rules();
        let english = candidate(&topic, &video("a", "Periodic Table", 10), None, 1.0, &r);
        let hindi = candidate(
            &topic,
            &Video {
                language: None,
                ..video("b", "Periodic Table in Hindi", 10)
            },
            None,
            1.0,
            &r,
        );
        assert!(hindi.score < english.score);
        let both = Rules {
            languages: vec!["en".into(), "hi".into()],
            ..r
        };
        let hindi_ok = candidate(
            &topic,
            &Video {
                language: None,
                ..video("b", "Periodic Table in Hindi", 10)
            },
            None,
            1.0,
            &both,
        );
        assert!(hindi_ok.score > hindi.score);
    }

    #[test]
    fn one_video_for_two_topics_is_shared_not_repeated() {
        let topics = [
            Topic::new("Dependency theory"),
            Topic::new("World systems theory"),
            Topic::new("Migration theory"),
        ];
        let long = video("long", "Dependency theory and world systems", 30);
        let found = vec![
            vec![candidate(
                &topics[0],
                &long,
                covered(0.9, &[]),
                1.0,
                &rules(),
            )],
            vec![
                candidate(&topics[1], &long, covered(0.85, &[]), 1.0, &rules()),
                candidate(
                    &topics[1],
                    &video("b", "World systems theory", 9),
                    covered(0.5, &[]),
                    1.0,
                    &rules(),
                ),
            ],
            vec![candidate(
                &topics[2],
                &video("c", "Migration theory", 9),
                covered(0.7, &[]),
                1.0,
                &rules(),
            )],
        ];
        let picks = choose(&topics, found, |topic, video| {
            let score = if topic.title.contains("Migration") {
                0.1
            } else {
                0.85
            };
            Some(candidate(topic, video, covered(score, &[]), 1.0, &rules()))
        });
        let ids: Vec<_> = picks
            .iter()
            .map(|p| (p.main.as_ref().unwrap().video.id.as_str(), p.shared_with))
            .collect();
        assert_eq!(ids, [("long", None), ("long", Some(0)), ("c", None)]);
        assert_eq!(picks[1].backup.as_ref().unwrap().video.id, "b");
    }

    #[test]
    fn the_backup_fills_the_gap() {
        let topic = Topic {
            subtopics: vec!["Comets".into(), "Moons".into()],
            ..Topic::new("Planets")
        };
        let main = candidate(
            &topic,
            &video("m", "Planets and moons", 12),
            covered(0.8, &["Comets"]),
            1.0,
            &rules(),
        );
        let same = candidate(
            &topic,
            &video("s", "Planets and moons", 12),
            covered(0.78, &["Comets"]),
            1.0,
            &rules(),
        );
        let fills = candidate(
            &topic,
            &video("f", "Planets and comets", 12),
            covered(0.6, &["Moons"]),
            1.0,
            &rules(),
        );
        assert_eq!(
            backup_for(&main, &[main.clone(), same, fills])
                .unwrap()
                .video
                .id,
            "f"
        );
    }

    #[test]
    fn the_same_video_is_shared_even_without_captions() {
        let topics = [
            Topic::new("Coral Reefs"),
            Topic::new("Coral Reefs bleaching"),
        ];
        let v = video("v", "Coral Reefs in India", 20);
        let found = topics
            .iter()
            .map(|t| vec![candidate(t, &v, None, 1.0, &rules())])
            .collect();
        assert_eq!(choose(&topics, found, |_, _| None)[1].shared_with, Some(0));
    }

    #[test]
    fn a_video_made_for_the_topic_beats_a_general_one() {
        let topics = [Topic::new("Geometry"), Topic::new("3D Geometry")];
        let general = video("general", "Geometry", 30);
        let special = video("special", "3D Geometry", 12);
        let score = |t: &Topic, v: &Video| candidate(t, v, covered(1.0, &[]), 1.0, &rules());
        let found = vec![
            vec![score(&topics[0], &general)],
            vec![score(&topics[1], &special)],
        ];
        let picks = choose(&topics, found, |t, v| Some(score(t, v)));
        assert_eq!(picks[1].main.as_ref().unwrap().video.id, "special");
        assert_eq!(picks[1].shared_with, None);
    }

    #[test]
    fn a_video_nobody_can_check_needs_a_good_title() {
        let topic = Topic::new("Shotgun Sequencing");
        let game = video("game", "Shotgun battle in a fortress", 24);
        let found = vec![vec![candidate(&topic, &game, None, 0.75, &rules())]];
        assert_eq!(choose(&[topic], found, |_, _| None)[0].main, None);
    }

    #[test]
    fn a_video_from_another_field_ranks_lower() {
        let topic = Topic::new("Mercury in Water");
        let v = video("v", "Mercury: water on the planet", 10);
        let (inside, outside) = (
            candidate(&topic, &v, covered(0.9, &[]), 1.0, &rules()),
            candidate(&topic, &v, covered(0.9, &[]), 0.1, &rules()),
        );
        assert!(outside.score < 0.7 * inside.score);
    }

    #[test]
    fn nothing_good_means_no_pick() {
        let topics = [Topic::new("Mercury in Water")];
        let found = vec![vec![candidate(
            &topics[0],
            &video("x", "Funny cats", 10),
            covered(0.05, &[]),
            1.0,
            &rules(),
        )]];
        assert!(choose(&topics, found, |_, _| None)[0].main.is_none());
    }
}
