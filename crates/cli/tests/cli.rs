//! Runs the real program. Nothing here goes to the network: the full run gets
//! its search results and captions from a cache that the test fills first.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use syllabreel_core::{
    Plan, Syllabus, Topic, Video, cache::Cache, captions::Captions, query::queries, source::Checked,
};

/// A folder of its own for each test, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("syllabreel-cli-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Dir(path)
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache.sqlite")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_syllabreel"))
            .args(args)
            .current_dir(&self.0)
            .env("SYLLABREEL_CACHE", self.cache())
            .env_remove("YOUTUBE_API_KEY")
            .output()
            .unwrap()
    }

    fn error(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?} should fail");
        String::from_utf8(output.stderr).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
        .display()
        .to_string()
}

const DATES: [&str; 6] = [
    "--start",
    "2026-01-01",
    "--exam",
    "2026-01-04",
    "--hours",
    "1",
];

#[test]
fn topics_can_be_written_and_read_back() {
    let dir = Dir::new("topics");
    let output = dir.run(&["topics", &fixture("anthropology.txt"), "-o", "topics.json"]);
    assert!(output.status.success(), "{output:?}");
    let first: Syllabus =
        serde_json::from_str(&std::fs::read_to_string(dir.0.join("topics.json")).unwrap()).unwrap();
    assert_eq!(first.topics.len(), 11);

    let again = dir.run(&["topics", "topics.json", "--course", "Another name"]);
    let second: Syllabus = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(second.course, "Another name");
    assert_eq!(second.topics, first.topics);
}

#[test]
fn a_whole_plan_comes_from_the_cache() {
    let dir = Dir::new("plan");
    let syllabus = Syllabus {
        course: "Sociology".into(),
        topics: vec![
            Topic::new("Dependency theory"),
            Topic::new("Kinship systems"),
        ],
    };
    std::fs::write(
        dir.0.join("topics.json"),
        serde_json::to_string(&syllabus).unwrap(),
    )
    .unwrap();

    let video = Video {
        id: "aaaaaaaaaaa".into(),
        title: "Dependency theory explained".into(),
        channel: "A teacher".into(),
        seconds: 1200,
        views: Some(50_000),
        language: Some("en".into()),
        ..Default::default()
    };
    let lines = (0..60)
        .map(|i| {
            (
                i * 20,
                "dependency theory says the periphery depends on the core".to_string(),
            )
        })
        .collect();
    {
        let cache = Cache::open(&dir.cache()).unwrap();
        for (i, topic) in syllabus.topics.iter().enumerate() {
            let results = if i == 0 {
                vec![video.clone()]
            } else {
                Vec::new()
            };
            for query in queries(topic, &syllabus.course) {
                cache.put("search", &query, &results).unwrap();
            }
        }
        cache
            .put(
                "checked",
                &format!("{} en", video.id),
                &Checked {
                    video: video.clone(),
                    captions: Captions { lines },
                    blocked: false,
                },
            )
            .unwrap();
    }

    let output = dir.run(
        &[
            &[
                "plan",
                "topics.json",
                "--yes",
                "--speed",
                "1.5",
                "--out",
                "result",
            ],
            &DATES[..],
        ]
        .concat(),
    );
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("1 of 2 topics have a video."), "{stdout}");

    let plan: Plan =
        serde_json::from_str(&std::fs::read_to_string(dir.0.join("result/plan.json")).unwrap())
            .unwrap();
    let main = plan.picks[0].main.as_ref().unwrap();
    assert_eq!(main.video.id, video.id);
    assert!(main.coverage.as_ref().unwrap().score > 0.9);
    assert!(
        plan.picks[1].main.is_none(),
        "a topic without results stays open"
    );
    assert_eq!(
        (plan.totals.seconds_1x, plan.totals.seconds_1_5x),
        (1200, 800)
    );
    let markdown = std::fs::read_to_string(dir.0.join("result/plan.md")).unwrap();
    assert!(
        markdown.contains("https://youtu.be/aaaaaaaaaaa"),
        "{markdown}"
    );
}

#[test]
fn topics_are_shown_before_anything_is_searched() {
    let dir = Dir::new("confirm");
    let error = dir.error(&[&["plan", &fixture("open-source-course.txt")], &DATES[..]].concat());
    assert!(error.contains("--yes"), "{error}");
    assert!(error.contains("  1. "), "{error}");
}

#[test]
fn mistakes_are_explained() {
    let dir = Dir::new("mistakes");
    let syllabus = fixture("anthropology.txt");
    let late = dir.error(&[
        "plan",
        &syllabus,
        "--yes",
        "--start",
        "2026-01-04",
        "--exam",
        "2026-01-04",
        "--hours",
        "1",
    ]);
    assert!(late.contains("no days left"), "{late}");
    let hours = dir.error(&[
        "plan",
        &syllabus,
        "--yes",
        "--start",
        "2026-01-01",
        "--exam",
        "2026-01-04",
        "--hours",
        "30",
    ]);
    assert!(hours.contains("hours per day"), "{hours}");
    let missing = dir.error(&["topics", "nothing-here.pdf"]);
    assert!(missing.contains("nothing-here.pdf"), "{missing}");
    std::fs::write(dir.0.join("broken.json"), "[1, 2").unwrap();
    assert!(
        dir.error(&["topics", "broken.json"])
            .contains("not a topics file")
    );
}

#[test]
fn quota_starts_at_zero() {
    let dir = Dir::new("quota");
    let output = dir.run(&["quota"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "0 of 100 Data API searches used today"
    );
}
