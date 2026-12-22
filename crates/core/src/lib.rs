//! Syllabreel core: from a syllabus to one checked video per topic and a day plan.
//!
//! The pipeline is: [`ingest`] reads the file, [`topics`] finds the topics in
//! course order, [`source`] searches YouTube, [`coverage`] checks the captions,
//! [`rank`] picks and removes duplicates, [`budget`] fits the time to the days
//! left, and [`output`] writes markdown. [`pipeline`] joins the steps.

pub mod budget;
pub mod cache;
pub mod captions;
pub mod coverage;
pub mod ingest;
pub mod model;
pub mod output;
pub mod phonetic;
pub mod pipeline;
pub mod query;
pub mod rank;
pub mod source;
pub mod text;
pub mod topics;
pub mod trust;

pub use model::*;

/// Everything that can go wrong in the core.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {path}: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{program} was not found. Install it and make sure it is on PATH. {hint}")]
    MissingProgram { program: String, hint: String },
    #[error("{program} failed: {message}")]
    Program { program: String, message: String },
    #[error(
        "no topics found in the syllabus. Write one topic per line, or pass a topics JSON file"
    )]
    NoTopics,
    #[error(
        "the daily limit of {limit} YouTube Data API searches is used up; it resets at midnight Pacific time"
    )]
    QuotaExhausted { limit: u32 },
    #[error("YouTube Data API: {0}")]
    Api(String),
    #[error("cache: {0}")]
    Cache(#[from] rusqlite::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;
