//! `syllabreel`: syllabus and exam date in, one checked video per topic and a day plan out.

use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, Utc};
use clap::{Args, Parser, Subcommand};
use syllabreel_core::{
    Syllabus,
    budget::{Budget, plan},
    cache::{Cache, DAILY_SEARCHES},
    ingest,
    output::markdown,
    pipeline::Pipeline,
    rank::Rules,
    text::hours,
    topics,
};

#[derive(Parser)]
#[command(
    version,
    about = "Syllabus and exam date in, one checked video per topic and a day plan out"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read a syllabus and write its topics as JSON, to check and edit before planning
    Topics {
        /// Syllabus as PDF or text
        syllabus: PathBuf,
        /// Where to write the JSON (default: standard output)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Course name, if the syllabus does not say it
        #[arg(long)]
        course: Option<String>,
    },
    /// Find videos for every topic and fit them to the days before the exam
    Plan(PlanArgs),
    /// Show how many Data API searches are used today
    Quota,
}

#[derive(Args)]
struct PlanArgs {
    /// Syllabus as PDF or text, or a topics JSON file from `syllabreel topics`
    syllabus: PathBuf,
    /// Exam date, YYYY-MM-DD. The exam day itself is not used
    #[arg(long)]
    exam: NaiveDate,
    /// Hours of watching per day
    #[arg(long)]
    hours: f64,
    /// Playback speed the day plan is made for
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    /// First day of the plan, YYYY-MM-DD (default: today)
    #[arg(long)]
    start: Option<NaiveDate>,
    /// Course name, if the syllabus does not say it
    #[arg(long)]
    course: Option<String>,
    /// Languages you understand, for example "en,hi"
    #[arg(long, default_value = "en", value_delimiter = ',')]
    lang: Vec<String>,
    /// Longest video to accept, in minutes
    #[arg(long, default_value_t = 75)]
    max_minutes: u32,
    /// Folder for plan.md and plan.json
    #[arg(short, long, default_value = "out")]
    out: PathBuf,
    /// yt-dlp processes at the same time (about 100 MB of memory each)
    #[arg(long, default_value_t = 3)]
    jobs: usize,
    /// Do not ask before searching
    #[arg(short, long)]
    yes: bool,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Topics {
            syllabus,
            out,
            course,
        } => {
            let json = serde_json::to_string_pretty(&load(&syllabus, course)?)? + "\n";
            match out {
                Some(path) => {
                    write(&path, &json)?;
                    eprintln!(
                        "Topics written to {}. Check them, then run: syllabreel plan {}",
                        path.display(),
                        path.display()
                    );
                }
                None => print!("{json}"),
            }
            Ok(())
        }
        Command::Plan(args) => make_plan(args),
        Command::Quota => {
            println!(
                "{} of {DAILY_SEARCHES} Data API searches used today",
                open_cache()?.searches_used(Utc::now())?
            );
            Ok(())
        }
    }
}

fn make_plan(args: PlanArgs) -> Result<()> {
    let today = Local::now().date_naive();
    let budget = Budget {
        exam: args.exam,
        start: args.start.unwrap_or(today),
        hours_per_day: args.hours,
        speed: args.speed,
    };
    budget.check()?;
    let syllabus = load(&args.syllabus, args.course)?;
    if !args.yes && !confirm(&syllabus)? {
        bail!(
            "stopped. Write the topics to a file with `syllabreel topics`, edit it, and pass that file to `syllabreel plan`"
        );
    }

    let mut rules = Rules::new(today);
    rules.fit(budget.video_seconds(), syllabus.topics.len());
    rules.max_seconds = args.max_minutes.saturating_mul(60);
    rules.languages = args
        .lang
        .iter()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    let Some(language) = rules.languages.first().cloned() else {
        bail!("--lang needs at least one language, for example en")
    };

    let cache = open_cache()?;
    let key = std::env::var("YOUTUBE_API_KEY").ok();
    let progress = |step: &str| eprintln!("  {step}");
    let mut pipeline = Pipeline::new(&cache, key, &language);
    pipeline.jobs = args.jobs.max(1);
    pipeline.progress = &progress;
    let picks = pipeline.rank(&syllabus, &rules)?;
    let plan = plan(&syllabus.course, picks, &budget)?;

    let (md, json) = (args.out.join("plan.md"), args.out.join("plan.json"));
    write(&md, &markdown(&plan))?;
    write(&json, &(serde_json::to_string_pretty(&plan)? + "\n"))?;

    let found = plan.picks.iter().filter(|p| p.main.is_some()).count();
    let t = &plan.totals;
    println!("{found} of {} topics have a video.", plan.picks.len());
    println!(
        "Whole list: {} at 1x, {} at 1.5x. Time there is: {}.",
        hours(t.seconds_1x),
        hours(t.seconds_1_5x),
        hours(t.available)
    );
    if !plan.optional.is_empty() {
        println!(
            "{} topics do not fit at {}x and are marked optional.",
            plan.optional.len(),
            plan.speed
        );
    }
    println!("Written: {} and {}", md.display(), json.display());
    Ok(())
}

/// A topics JSON file is taken as it is, anything else is parsed as a syllabus.
fn load(path: &Path, course: Option<String>) -> Result<Syllabus> {
    let text = ingest::read(path)?;
    let mut syllabus: Syllabus = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        serde_json::from_str(&text)
            .with_context(|| format!("{} is not a topics file", path.display()))?
    } else {
        topics::parse(&text)?
    };
    if let Some(course) = course {
        syllabus.course = course;
    }
    if syllabus.topics.is_empty() {
        bail!("{} has no topics", path.display());
    }
    Ok(syllabus)
}

fn confirm(syllabus: &Syllabus) -> Result<bool> {
    eprintln!(
        "{}\n",
        if syllabus.course.is_empty() {
            "Course name not found; add --course for better results"
        } else {
            &syllabus.course
        }
    );
    for (i, topic) in syllabus.topics.iter().enumerate() {
        eprintln!(
            "{:>3}. {}{}",
            i + 1,
            topic.title,
            if topic.important { " (important)" } else { "" }
        );
        if !topic.subtopics.is_empty() {
            eprintln!("       {}", topic.subtopics.join("; "));
        }
    }
    if !std::io::stdin().is_terminal() {
        bail!("check the topics above, then run again with --yes");
    }
    eprint!("\nAre these the topics? [Y/n] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_lowercase().as_str(),
        "" | "y" | "yes"
    ))
}

fn open_cache() -> Result<Cache> {
    let path = syllabreel_core::cache::default_path()
        .context("no folder for the cache; set SYLLABREEL_CACHE to a file path")?;
    Cache::open(&path).with_context(|| format!("cannot open the cache at {}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}
