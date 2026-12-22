//! Scores a list of videos made by hand next to the picks of a plan, with the
//! same rules for both.
//!
//! cargo run --example compare -- plan.json hand.json en,hi
//!
//! hand.json holds one list of video ids per topic, in the order of the plan:
//! [["dQw4w9WgXcQ"], [], ...]. The score is Syllabreel's own, so it shows where
//! the two lists differ, not which video teaches better.

use anyhow::{Context, Result, ensure};
use syllabreel_core::{Plan, Syllabus, cache, pipeline::Pipeline, rank::Rules};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 3,
        "usage: compare <plan.json> <hand.json> <languages>"
    );
    let plan: Plan =
        serde_json::from_str(&std::fs::read_to_string(&args[0])?).context("plan.json")?;
    let hand: Vec<Vec<String>> =
        serde_json::from_str(&std::fs::read_to_string(&args[1])?).context("hand.json")?;
    ensure!(
        hand.len() == plan.picks.len(),
        "{} lists for {} topics",
        hand.len(),
        plan.picks.len()
    );

    let mut rules = Rules::new(chrono::Local::now().date_naive());
    rules.languages = args[2].split(',').map(String::from).collect();
    rules.fit(
        (f64::from(plan.totals.available) * plan.speed) as u32,
        plan.picks.len(),
    );
    let syllabus = Syllabus {
        course: plan.course.clone(),
        topics: plan.picks.iter().map(|p| p.topic.clone()).collect(),
    };
    let ids: Vec<Vec<String>> = plan
        .picks
        .iter()
        .zip(&hand)
        .map(|(pick, hand)| {
            pick.main
                .iter()
                .map(|m| m.video.id.clone())
                .chain(hand.iter().cloned())
                .collect()
        })
        .collect();

    let cache = cache::Cache::open(&cache::default_path().context("no cache folder")?)?;
    let mut pipeline = Pipeline::new(&cache, None, &rules.languages[0]);
    pipeline.progress = &|line| eprintln!("{line}");
    let scored = pipeline.score_videos(&syllabus, &ids, &rules)?;

    let (mut better, mut equal, mut compared) = (0, 0, 0);
    for ((pick, hand), scored) in plan.picks.iter().zip(&hand).zip(&scored) {
        println!("\n{}", pick.topic.title);
        let main = pick.main.as_ref().map(|m| m.video.id.as_str());
        for c in scored {
            let who = if Some(c.video.id.as_str()) == main {
                "plan"
            } else {
                "hand"
            };
            let coverage = c
                .coverage
                .as_ref()
                .map_or("no captions".into(), |v| format!("covers {:.2}", v.score));
            println!(
                "  {who} {:.2} {} {coverage}, {} min, {}",
                c.score,
                c.video.id,
                c.video.seconds / 60,
                c.video.title
            );
        }
        if hand.is_empty() {
            continue;
        }
        compared += 1;
        let best_hand = scored
            .iter()
            .filter(|c| hand.contains(&c.video.id))
            .map(|c| c.score)
            .fold(0.0, f64::max);
        let ours = scored
            .iter()
            .find(|c| Some(c.video.id.as_str()) == main)
            .map_or(0.0, |c| c.score);
        if main.is_some_and(|m| hand.iter().any(|h| h == m)) || (ours - best_hand).abs() < 0.02 {
            equal += 1;
        } else if ours > best_hand {
            better += 1;
        }
    }
    println!(
        "\n{compared} topics compared: plan scores higher in {better}, same in {equal}, lower in {}",
        compared - better - equal
    );
    Ok(())
}
