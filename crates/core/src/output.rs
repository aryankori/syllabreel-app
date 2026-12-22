//! Writes a plan as markdown. The JSON output is the [`Plan`] itself.

use std::fmt::Write;

use chrono::NaiveDate;

use crate::{
    Candidate, Pick, Plan,
    text::{at_speed, clock, hours},
};

pub fn markdown(plan: &Plan) -> String {
    let mut out = String::new();
    let t = &plan.totals;
    let name = if plan.course.is_empty() {
        "Video plan".to_string()
    } else {
        format!("{}: video plan", clean(&plan.course))
    };
    // Writing to a String cannot fail.
    let _ = writeln!(out, "# {name}\n");
    let _ = writeln!(
        out,
        "Exam: {}. {} days, {} hours a day, planned at {}x.\n",
        date(&plan.exam),
        t.days,
        plan.hours_per_day,
        plan.speed
    );

    out.push_str("## Time\n\n| Speed | Whole list | Fits |\n|---|---|---|\n");
    for (speed, seconds) in [
        ("1x", t.seconds_1x),
        ("1.25x", t.seconds_1_25x),
        ("1.5x", t.seconds_1_5x),
        ("2x", t.seconds_2x),
    ] {
        let fits = if seconds <= t.available { "yes" } else { "no" };
        let _ = writeln!(out, "| {speed} | {} | {fits} |", hours(seconds));
    }
    let _ = writeln!(
        out,
        "\nTime there is: {}. The day plan uses {}.\n",
        hours(t.available),
        hours(t.planned)
    );

    out.push_str("## Videos in course order\n\n| # | Session | Topic | Video | Channel | 1x | 1.5x | Covers | Backup |\n|---|---|---|---|---|---|---|---|---|\n");
    for (i, pick) in plan.picks.iter().enumerate() {
        let _ = writeln!(out, "{}", row(plan, i, pick));
    }

    out.push_str("\n## Day plan\n");
    for day in &plan.days {
        let total: u32 = day.slots.iter().map(|s| s.clock_seconds).sum();
        let _ = writeln!(out, "\n### {} ({})\n", date(&day.date), hours(total));
        for slot in &day.slots {
            let Some(main) = &plan.picks[slot.topic].main else {
                continue;
            };
            let whole = slot.from == 0 && slot.to == main.video.seconds;
            let part = if whole {
                String::new()
            } else {
                format!(", from {} to {}", clock(slot.from), clock(slot.to))
            };
            let _ = writeln!(
                out,
                "- [ ] {}. [{}]({}){part}: {}",
                slot.topic + 1,
                link_text(&main.video.title),
                main.video.url_at(slot.from),
                hours(slot.clock_seconds)
            );
        }
    }
    notes(plan, &mut out);
    out
}

fn row(plan: &Plan, i: usize, pick: &Pick) -> String {
    let topic = cell(&pick.topic.title);
    let head = format!("| {} | {} | {topic} |", i + 1, cell(&pick.topic.sessions));
    let Some(main) = &pick.main else {
        return format!("{head} nothing good enough found | | | | | |");
    };
    let start = main.coverage.as_ref().map_or(0, |c| c.starts_at);
    let mut video = format!("[{}]({})", link_text(&main.video.title), main.video.url());
    if let Some(first) = pick.shared_with {
        let _ = write!(
            video,
            " (same video as {}, go to [{}]({}))",
            first + 1,
            clock(start),
            main.video.url_at(start)
        );
    } else if start > 0 {
        let _ = write!(
            video,
            " (topic starts at [{}]({}))",
            clock(start),
            main.video.url_at(start)
        );
    }
    if plan.optional.contains(&i) {
        video.push_str(" (optional: no time left)");
    }
    let (normal, fast) = if pick.shared_with.is_some() {
        ("0:00".to_string(), "0:00".to_string())
    } else {
        (
            clock(main.video.seconds),
            clock(at_speed(main.video.seconds, 1.5)),
        )
    };
    let backup = pick.backup.as_ref().map_or(String::new(), |b| {
        format!(
            "[{}]({}), {}",
            link_text(&b.video.channel),
            b.video.url(),
            clock(b.video.seconds)
        )
    });
    format!(
        "{head} {video} | {} | {normal} | {fast} | {} | {backup} |",
        cell(&main.video.channel),
        covers(main)
    )
}

fn covers(c: &Candidate) -> String {
    c.coverage
        .as_ref()
        .map_or("not checked".into(), |v| format!("{:.0}%", v.score * 100.0))
}

/// What a person should know before trusting the list.
fn notes(plan: &Plan, out: &mut String) {
    let list = |test: &dyn Fn(usize, &Pick) -> bool| -> String {
        plan.picks
            .iter()
            .enumerate()
            .filter(|(i, p)| test(*i, p))
            .map(|(i, _)| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut lines = Vec::new();
    let none = list(&|_, p| p.main.is_none());
    if !none.is_empty() {
        lines.push(format!(
            "No good video for topic {none}. Use your notes or the reading list."
        ));
    }
    let unchecked = list(&|_, p| p.main.as_ref().is_some_and(|m| m.coverage.is_none()));
    if !unchecked.is_empty() {
        lines.push(format!("No captions to check for topic {unchecked}. These were picked by title, channel and length only."));
    }
    let shortened = list(&|i, _| plan.shortened.contains(&i));
    if !shortened.is_empty() {
        lines.push(format!("Changed to a shorter video to save time: topic {shortened}. The longer one is the backup."));
    }
    let optional = list(&|i, _| plan.optional.contains(&i));
    if !optional.is_empty() {
        lines.push(format!(
            "Left out of the day plan because the time does not fit: topic {optional}."
        ));
    }
    for (i, pick) in plan.picks.iter().enumerate() {
        let missing = pick
            .main
            .as_ref()
            .and_then(|m| m.coverage.as_ref())
            .map_or(&[][..], |c| &c.missing);
        if !missing.is_empty() {
            lines.push(format!(
                "Topic {}: the video does not mention {}.",
                i + 1,
                clean(&missing.join("; "))
            ));
        }
    }
    if !lines.is_empty() {
        out.push_str("\n## Check these yourself\n\n");
        for line in lines {
            let _ = writeln!(out, "- {line}");
        }
    }
}

fn date(iso: &str) -> String {
    iso.parse::<NaiveDate>().map_or_else(
        |_| iso.to_string(),
        |d| d.format("%a %-d %b %Y").to_string(),
    )
}

/// One line, with plain hyphens instead of long dashes.
fn clean(text: &str) -> String {
    text.replace(['\u{2013}', '\u{2014}', '\u{2015}', '\u{2212}'], "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn cell(text: &str) -> String {
    clean(text).replace('|', "/")
}

fn link_text(text: &str) -> String {
    cell(text).replace('[', "(").replace(']', ")")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Coverage, Topic, Video,
        budget::{Budget, plan},
    };

    #[test]
    fn markdown_shows_everything_that_matters() {
        let video = |id: &str, title: &str, minutes: u32| Video {
            id: id.into(),
            title: title.into(),
            channel: "A | B".into(),
            seconds: minutes * 60,
            ..Default::default()
        };
        let main = Candidate {
            video: video("aaa", "Kinship \u{2013} descent [part 1] | lineage", 12),
            score: 0.8,
            coverage: Some(Coverage {
                score: 0.75,
                starts_at: 95,
                missing: vec!["Residence Rules".into()],
            }),
        };
        let backup = Candidate {
            video: video("bbb", "Other", 9),
            score: 0.6,
            coverage: None,
        };
        let picks = vec![
            Pick {
                topic: Topic {
                    sessions: "11-12".into(),
                    ..Topic::new("Kinship")
                },
                main: Some(main.clone()),
                backup: Some(backup),
                shared_with: None,
            },
            Pick {
                topic: Topic::new("Lineage"),
                main: Some(main),
                backup: None,
                shared_with: Some(0),
            },
            Pick {
                topic: Topic::new("Ritual"),
                main: None,
                backup: None,
                shared_with: None,
            },
        ];
        let budget = Budget {
            exam: "2027-01-06".parse().unwrap(),
            start: "2027-01-04".parse().unwrap(),
            hours_per_day: 1.0,
            speed: 1.5,
        };
        let text = markdown(&plan("Sociology", picks, &budget).unwrap());
        for expected in [
            "# Sociology: video plan",
            "Exam: Wed 6 Jan 2027. 2 days, 1 hours a day, planned at 1.5x.",
            "| 1.5x | 8 min | yes |",
            "| 1 | 11-12 | Kinship | [Kinship - descent (part 1) / lineage](https://youtu.be/aaa) (topic starts at [1:35](https://youtu.be/aaa?t=95)) | A / B | 12:00 | 8:00 | 75% | [A / B](https://youtu.be/bbb), 9:00 |",
            "(same video as 1, go to [1:35](https://youtu.be/aaa?t=95)) | A / B | 0:00 | 0:00 |",
            "| 3 |  | Ritual | nothing good enough found |",
            "### Mon 4 Jan 2027 (8 min)",
            "- [ ] 1. [Kinship - descent (part 1) / lineage](https://youtu.be/aaa): 8 min",
            "No good video for topic 3.",
            "Topic 1: the video does not mention Residence Rules.",
        ] {
            assert!(text.contains(expected), "missing: {expected}\n\n{text}");
        }
        assert!(!text.contains(['\u{2013}', '\u{2014}']));
    }
}
