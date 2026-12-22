//! MCP server over stdio. The calling agent reads the syllabus and passes the
//! topics, so the server needs no language model of its own.
//!
//! `find_videos` looks at one topic. `rank_and_dedupe` works on a whole topic
//! list and stores the picks under a run id. `plan` turns a run into a day plan,
//! and can be called again with other dates without searching again.

use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{Local, NaiveDate, Utc};
use rmcp::{
    Json, ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use syllabreel_core::{
    Candidate, Pick, Syllabus, Topic,
    budget::{self, Budget},
    cache::{self, Cache},
    output::markdown,
    pipeline::Pipeline,
    rank::Rules,
};

/// Runs are kept as long as the rest of the cache.
const RUN_DAYS: i64 = 30;

#[derive(Deserialize, JsonSchema)]
struct FindVideos {
    /// The topic, with the parts a good video should cover as subtopics.
    topic: Topic,
    /// Course name, for example "Organic Chemistry". Helps with short topics.
    #[serde(default)]
    course: String,
    /// Languages the viewer understands, best first. Default: ["en"].
    #[serde(default)]
    languages: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct FoundVideos {
    /// Best first.
    videos: Vec<Candidate>,
}

#[derive(Deserialize, JsonSchema)]
struct RankAndDedupe {
    /// Course name, for example "Organic Chemistry".
    #[serde(default)]
    course: String,
    /// All topics in course order. Show the list to the user before calling this.
    topics: Vec<Topic>,
    /// Languages the viewer understands, best first. Default: ["en"].
    #[serde(default)]
    languages: Vec<String>,
    /// Wished length of one video in minutes. Default: 15.
    #[serde(default)]
    minutes_per_topic: Option<u32>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Ranked {
    /// Pass this to `plan`.
    run_id: String,
    course: String,
    picks: Vec<Pick>,
}

#[derive(Deserialize, JsonSchema)]
struct PlanRequest {
    /// The run id from `rank_and_dedupe`.
    run_id: String,
    /// Exam date, YYYY-MM-DD. The exam day itself is not used.
    exam_date: String,
    hours_per_day: f64,
    /// Playback speed, for example 1.5. Default: 1.
    #[serde(default)]
    speed: Option<f64>,
    /// First day, YYYY-MM-DD. Default: today.
    #[serde(default)]
    start_date: Option<String>,
}

#[derive(Clone)]
struct Server {
    tool_router: ToolRouter<Self>,
    cache: Arc<Cache>,
}

#[tool_router]
impl Server {
    #[tool(
        description = "Find videos for one topic. Checks real length, views, channel and captions, and returns scored videos, best first."
    )]
    async fn find_videos(
        &self,
        Parameters(request): Parameters<FindVideos>,
    ) -> Result<Json<FoundVideos>, String> {
        self.blocking(move |cache| {
            let rules = rules(request.languages);
            let videos = pipeline(cache, &rules).find(&request.topic, &request.course, &rules)?;
            Ok(Json(FoundVideos { videos }))
        })
        .await
    }

    #[tool(
        description = "Pick one video and one backup for every topic, in course order. A lecture that covers several topics is used once, with timestamps. Returns a run_id for the plan tool. A list of 25 topics takes a few minutes the first time."
    )]
    async fn rank_and_dedupe(
        &self,
        Parameters(request): Parameters<RankAndDedupe>,
    ) -> Result<Json<Ranked>, String> {
        self.blocking(move |cache| {
            if request.topics.is_empty() {
                return Err(syllabreel_core::Error::NoTopics);
            }
            let mut rules = rules(request.languages);
            if let Some(minutes) = request.minutes_per_topic {
                rules.target_seconds = minutes.clamp(3, 60) * 60;
            }
            let syllabus = Syllabus {
                course: request.course,
                topics: request.topics,
            };
            let picks = pipeline(cache, &rules).rank(&syllabus, &rules)?;
            let ranked = Ranked {
                run_id: format!("run-{}", Utc::now().timestamp_millis()),
                course: syllabus.course,
                picks,
            };
            cache.put("run", &ranked.run_id, &ranked)?;
            Ok(Json(ranked))
        })
        .await
    }

    #[tool(
        description = "Fit a run to the days before the exam. Returns markdown with the video table, watch time at 1x to 2x and a day plan. When time is short, some topics are marked optional."
    )]
    async fn plan(&self, Parameters(request): Parameters<PlanRequest>) -> Result<String, String> {
        self.blocking(move |cache| {
            let run: Option<Ranked> = cache.get("run", &request.run_id, RUN_DAYS)?;
            let run = run.ok_or_else(|| {
                invalid(format!(
                    "no run {}. Call rank_and_dedupe first",
                    request.run_id
                ))
            })?;
            let start = request
                .start_date
                .as_deref()
                .map_or_else(|| Ok(Local::now().date_naive()), date)?;
            let budget = Budget {
                exam: date(&request.exam_date)?,
                start,
                hours_per_day: request.hours_per_day,
                speed: request.speed.unwrap_or(1.0),
            };
            Ok(markdown(&budget::plan(&run.course, run.picks, &budget)?))
        })
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "syllabreel",
    version = "0.1.0",
    instructions = "Turns a syllabus into one checked video per topic and a day plan. First read the syllabus and list its topics in course order; let the user confirm the list. Then call rank_and_dedupe with all topics, and plan with the run_id, the exam date and the hours per day."
)]
impl ServerHandler for Server {}

impl Server {
    /// Searches and yt-dlp block, so they run off the message loop. Errors become
    /// tool errors that the agent can read.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Cache) -> syllabreel_core::Result<T> + Send + 'static,
    ) -> std::result::Result<T, String> {
        let cache = self.cache.clone();
        tokio::task::spawn_blocking(move || work(&cache))
            .await
            .map_err(|e| format!("the server hit a bug: {e}"))?
            .map_err(|e| e.to_string())
    }
}

fn rules(languages: Vec<String>) -> Rules {
    let mut rules = Rules::new(Local::now().date_naive());
    if !languages.is_empty() {
        rules.languages = languages.iter().map(|l| l.trim().to_lowercase()).collect();
    }
    rules
}

fn pipeline<'a>(cache: &'a Cache, rules: &Rules) -> Pipeline<'a> {
    let mut pipeline = Pipeline::new(
        cache,
        std::env::var("YOUTUBE_API_KEY").ok(),
        &rules.languages[0],
    );
    // Standard output belongs to the protocol; progress goes to the log.
    pipeline.progress = &|step| eprintln!("syllabreel: {step}");
    pipeline
}

fn date(text: &str) -> syllabreel_core::Result<NaiveDate> {
    text.parse()
        .map_err(|_| invalid(format!("{text} is not a date; write YYYY-MM-DD")))
}

fn invalid(message: String) -> syllabreel_core::Error {
    syllabreel_core::Error::Invalid(message)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let path = cache::default_path()
        .context("no folder for the cache; set SYLLABREEL_CACHE to a file path")?;
    let cache = Cache::open(&path)
        .with_context(|| format!("cannot open the cache at {}", path.display()))?;
    let server = Server {
        tool_router: Server::tool_router(),
        cache: Arc::new(cache),
    };
    server.serve(stdio()).await?.waiting().await?;
    Ok(())
}
