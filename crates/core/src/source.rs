//! Where videos come from: the YouTube Data API or yt-dlp for searching, and
//! yt-dlp for details and captions.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
};

use chrono::Utc;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{Error, Result, Video, cache::Cache, captions::Captions};

/// Something that can search YouTube.
pub trait Search: Sync {
    fn name(&self) -> &'static str;
    fn search(&self, query: &str, limit: u32) -> Result<Vec<Video>>;
}

/// A video whose details were fetched one by one, with captions if it has any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub video: Video,
    pub captions: Captions,
    /// YouTube refused the captions for now. The result is then not cached.
    #[serde(default)]
    pub blocked: bool,
}

// ---------------------------------------------------------------- yt-dlp

/// yt-dlp as an external program.
pub struct YtDlp {
    pub program: PathBuf,
}

impl Default for YtDlp {
    fn default() -> Self {
        YtDlp {
            program: "yt-dlp".into(),
        }
    }
}

const FIELDS: &str = "%(.{id,title,channel,channel_id,duration,view_count,like_count,upload_date,language,live_status,availability})j";
/// No player JavaScript, stream manifests or translated captions: none are needed
/// for details, and each costs a request.
const LEAN: &str = "youtube:player_skip=js;skip=hls,dash,translated_subs";

/// The fields asked for in `FIELDS`, and the same names in a flat search result.
#[derive(Deserialize)]
struct Raw {
    id: String,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    channel_id: Option<String>,
    duration: Option<f64>,
    view_count: Option<u64>,
    like_count: Option<u64>,
    upload_date: Option<String>,
    language: Option<String>,
    live_status: Option<String>,
}

impl Raw {
    /// None for deleted and private videos, which come back without a length.
    fn into_video(self) -> Option<Video> {
        let live = matches!(self.live_status.as_deref(), Some("is_live" | "is_upcoming"));
        let date = self
            .upload_date
            .filter(|d| d.len() == 8 && d.is_ascii())
            .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]));
        Some(Video {
            id: self.id,
            title: self.title?,
            channel: self.channel.or(self.uploader).unwrap_or_default(),
            channel_id: self.channel_id.unwrap_or_default(),
            seconds: self.duration? as u32,
            views: self.view_count,
            likes: self.like_count,
            uploaded: date,
            language: self.language,
            live,
        })
    }
}

impl YtDlp {
    fn run(&self, args: &[&str]) -> Result<(String, String)> {
        let output = Command::new(&self.program)
            .args(["--ignore-config", "--no-warnings", "--encoding", "utf-8"])
            .args(args)
            .env("PYTHONIOENCODING", "utf-8")
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::MissingProgram {
                    program: self.program.display().to_string(),
                    hint: "See https://github.com/yt-dlp/yt-dlp".into(),
                },
                _ => Error::Program {
                    program: "yt-dlp".into(),
                    message: e.to_string(),
                },
            })?;
        let (out, err) = (
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        );
        // One bad video makes the exit code 1 while the rest is fine, so only an empty answer is a failure.
        if out.trim().is_empty() && !output.status.success() {
            let message = err
                .lines()
                .rev()
                .find(|l| l.contains("ERROR"))
                .unwrap_or("no output")
                .to_string();
            return Err(Error::Program {
                program: "yt-dlp".into(),
                message,
            });
        }
        Ok((out, err))
    }

    /// Details and original-language captions for a batch of videos. Videos that
    /// are gone or private are left out.
    pub fn check(&self, ids: &[String], languages: &[String]) -> Result<Vec<Checked>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let dir = TempDir::new()?;
        // "-orig" is the automatic track in the spoken language. Plain "en" on a
        // Hindi video asks for a machine translation, which YouTube answers with 429.
        let fields = format!("{FIELDS}\t%(subtitles)j");
        let (out, err) = self.captions_call(ids, ".*-orig", &["--print", &fields], dir.path())?;
        let mut blocked = err.contains("429");
        let mut found: Vec<Checked> = Vec::new();
        let mut manual: Vec<String> = Vec::new();
        for line in out.lines() {
            let mut fields = line.split('\t');
            let Some(mut video) = fields
                .next()
                .and_then(|f| serde_json::from_str::<Raw>(f).ok())
                .and_then(Raw::into_video)
            else {
                continue;
            };
            let written: Value = fields
                .next()
                .and_then(|f| serde_json::from_str(f).ok())
                .unwrap_or_default();
            let tracks = dir.tracks(&video.id);
            // The uploader's language tag is often wrong (Hindi lectures tagged
            // en-US). The automatic track is in the language that was heard. A
            // dubbed video has several; then the tag decides.
            let tag = video
                .language
                .as_deref()
                .map(base_language)
                .unwrap_or_default()
                .to_string();
            if !tracks.is_empty() && !tracks.iter().any(|(l, _)| *l == tag && tracks.len() > 1) {
                let understood = tracks.iter().find(|(l, _)| languages.contains(l));
                video.language = understood.or(tracks.first()).map(|(l, _)| l.clone());
            }
            let captions = pick_track(tracks, languages);
            let has_written = |l: &String| {
                written.as_object().is_some_and(|tracks| {
                    tracks
                        .keys()
                        .any(|k| k == l || k.starts_with(&format!("{l}-")))
                })
            };
            if captions.is_empty() && languages.iter().any(has_written) {
                manual.push(video.id.clone());
            }
            found.push(Checked {
                video,
                captions,
                blocked: false,
            });
        }
        if !manual.is_empty() {
            // Captions written by a person, for videos without an automatic track.
            let written = languages
                .iter()
                .map(|l| format!("{l}.*"))
                .collect::<Vec<_>>()
                .join(",");
            let (_, err) = self.written_captions(&manual, &written, dir.path())?;
            blocked |= err.contains("429");
            for checked in found.iter_mut().filter(|c| manual.contains(&c.video.id)) {
                checked.captions = pick_track(dir.tracks(&checked.video.id), languages);
            }
        }
        for checked in &mut found {
            checked.blocked = blocked && checked.captions.is_empty();
        }
        Ok(found)
    }

    fn captions_call(
        &self,
        ids: &[String],
        tracks: &str,
        extra: &[&str],
        dir: &Path,
    ) -> Result<(String, String)> {
        let template = dir.join("%(id)s.%(ext)s").display().to_string();
        let mut args = vec![
            "--skip-download",
            "--no-simulate",
            "--ignore-errors",
            "--ignore-no-formats-error",
            "--write-auto-subs",
            "--sub-langs",
            tracks,
            "--sub-format",
            "json3",
            "--extractor-args",
            LEAN,
            "-o",
            &template,
        ];
        args.extend(extra);
        let urls = watch_urls(ids);
        args.push("--");
        args.extend(urls.iter().map(String::as_str));
        self.run(&args)
    }

    fn written_captions(
        &self,
        ids: &[String],
        tracks: &str,
        dir: &Path,
    ) -> Result<(String, String)> {
        let template = dir.join("%(id)s.%(ext)s").display().to_string();
        let urls = watch_urls(ids);
        let mut args = vec![
            "--skip-download",
            "--no-simulate",
            "--ignore-errors",
            "--ignore-no-formats-error",
            "--write-subs",
            "--sub-langs",
            tracks,
            "--sub-format",
            "json3",
            "--extractor-args",
            LEAN,
            "-o",
            &template,
            "--print",
            "id",
            "--",
        ];
        args.extend(urls.iter().map(String::as_str));
        self.run(&args)
    }
}

/// "en-US" and "en-orig" are both "en".
fn base_language(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

/// The track in the viewer's best language, or else one in Hindi, whose English
/// terms can still be found by sound. Other languages cannot be checked.
fn pick_track(mut tracks: Vec<(String, Captions)>, languages: &[String]) -> Captions {
    let best = languages
        .iter()
        .map(String::as_str)
        .filter(|l| matches!(*l, "en" | "hi"))
        .chain(["en", "hi"])
        .find_map(|l| tracks.iter().position(|(track, _)| track == l));
    best.map(|i| tracks.swap_remove(i).1).unwrap_or_default()
}

fn watch_urls(ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| format!("https://www.youtube.com/watch?v={id}"))
        .collect()
}

impl Search for YtDlp {
    fn name(&self) -> &'static str {
        "yt-dlp"
    }

    fn search(&self, query: &str, limit: u32) -> Result<Vec<Video>> {
        let (out, _) = self.run(&[
            "--flat-playlist",
            "--dump-json",
            "--",
            &format!("ytsearch{limit}:{query}"),
        ])?;
        Ok(out
            .lines()
            .filter_map(|l| serde_json::from_str::<Raw>(l).ok())
            .filter_map(Raw::into_video)
            .collect())
    }
}

/// A private folder for caption files. It is removed when the check is done.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "syllabreel-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).map_err(|source| Error::Read {
            path: dir.display().to_string(),
            source,
        })?;
        Ok(TempDir(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Language and captions from the files yt-dlp wrote for this video. They are
    /// named `<id>.<language>.json3`.
    fn tracks(&self, id: &str) -> Vec<(String, Captions)> {
        let prefix = format!("{id}.");
        let mut tracks: Vec<(String, Captions)> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                let language =
                    base_language(name.strip_prefix(&prefix)?.strip_suffix(".json3")?).to_string();
                let captions =
                    Captions::from_json3(&std::fs::read_to_string(entry.path()).ok()?).ok()?;
                (!captions.is_empty()).then_some((language, captions))
            })
            .collect();
        tracks.sort_by(|a, b| a.0.cmp(&b.0));
        tracks
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------- Data API

/// YouTube Data API v3. Every search is booked in the cache first, so the daily
/// limit holds across runs.
pub struct DataApi<'a> {
    key: String,
    base: String,
    language: String,
    cache: &'a Cache,
}

impl<'a> DataApi<'a> {
    pub fn new(key: String, language: &str, cache: &'a Cache) -> Self {
        DataApi {
            key,
            base: "https://www.googleapis.com/youtube/v3".into(),
            language: language.into(),
            cache,
        }
    }

    #[cfg(test)]
    fn at(base: String, cache: &'a Cache) -> Self {
        DataApi {
            key: "test-key".into(),
            base,
            language: "en".into(),
            cache,
        }
    }

    /// The key travels in a header, so it cannot end up in an error message with the address.
    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut request =
            ureq::get(format!("{}/{path}", self.base)).header("X-Goog-Api-Key", &self.key);
        for (name, value) in query {
            request = request.query(name, value);
        }
        let mut response = request
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .build()
            .call()
            .map_err(|e| Error::Api(e.to_string()))?;
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| Error::Api(e.to_string()))?;
        if response.status().as_u16() != 200 {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_default();
            if parsed
                .pointer("/error/errors/0/reason")
                .and_then(Value::as_str)
                == Some("quotaExceeded")
            {
                return Err(Error::QuotaExhausted {
                    limit: crate::cache::DAILY_SEARCHES,
                });
            }
            let message = parsed
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("no message");
            return Err(Error::Api(format!("{}: {message}", response.status())));
        }
        Ok(serde_json::from_str(&body)?)
    }

    /// Details for any number of videos, 50 per request.
    pub fn details(&self, ids: &[String]) -> Result<Vec<Video>> {
        let mut found: HashMap<String, Video> = HashMap::new();
        for batch in ids.chunks(50) {
            let list: List = self.get(
                "videos",
                &[
                    ("part", "snippet,contentDetails,statistics"),
                    ("id", &batch.join(",")),
                    ("maxResults", "50"),
                ],
            )?;
            found.extend(
                list.items
                    .into_iter()
                    .filter_map(Item::into_video)
                    .map(|v| (v.id.clone(), v)),
            );
        }
        Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
    }
}

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    items: Vec<Item>,
}

/// One entry of `search.list` or `videos.list`; both are read by path because
/// most of the fields are optional.
#[derive(Deserialize)]
struct Item(Value);

impl Item {
    fn text(&self, path: &str) -> Option<String> {
        self.0
            .pointer(path)
            .and_then(Value::as_str)
            .map(String::from)
    }

    fn into_video(self) -> Option<Video> {
        let count = |path| self.text(path).and_then(|n| n.parse().ok());
        Some(Video {
            id: self.text("/id")?,
            title: self.text("/snippet/title")?,
            channel: self.text("/snippet/channelTitle").unwrap_or_default(),
            channel_id: self.text("/snippet/channelId").unwrap_or_default(),
            seconds: iso_seconds(&self.text("/contentDetails/duration")?)?,
            views: count("/statistics/viewCount"),
            likes: count("/statistics/likeCount"),
            uploaded: self
                .text("/snippet/publishedAt")
                .and_then(|d| d.get(..10).map(String::from)),
            language: self
                .text("/snippet/defaultAudioLanguage")
                .map(|l| l.split('-').next().unwrap_or_default().to_string()),
            live: self
                .text("/snippet/liveBroadcastContent")
                .is_some_and(|l| l != "none"),
        })
    }
}

/// "PT1H4M24S" is 3864 seconds.
fn iso_seconds(text: &str) -> Option<u32> {
    let mut total = 0;
    let mut number = String::new();
    for c in text.strip_prefix('P')?.chars() {
        match c {
            '0'..='9' => number.push(c),
            'T' => {}
            _ => {
                let value: u32 = std::mem::take(&mut number).parse().ok()?;
                total += value
                    * match c {
                        'D' => 86_400,
                        'H' => 3_600,
                        'M' => 60,
                        'S' => 1,
                        _ => return None,
                    };
            }
        }
    }
    Some(total)
}

impl Search for DataApi<'_> {
    fn name(&self) -> &'static str {
        "YouTube Data API"
    }

    fn search(&self, query: &str, limit: u32) -> Result<Vec<Video>> {
        self.cache.take_search(Utc::now())?;
        let limit = limit.min(50).to_string();
        let list: List = self.get(
            "search",
            &[
                ("part", "snippet"),
                ("type", "video"),
                ("maxResults", &limit),
                ("q", query),
                ("relevanceLanguage", &self.language),
            ],
        )?;
        let ids: Vec<String> = list
            .items
            .iter()
            .filter_map(|i| i.text("/id/videoId"))
            .collect();
        self.details(&ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn iso_durations() {
        assert_eq!(iso_seconds("PT1H4M24S"), Some(3_864));
        assert_eq!(iso_seconds("PT59S"), Some(59));
        assert_eq!(iso_seconds("P1DT2H"), Some(93_600));
        assert_eq!(iso_seconds("PT0S"), Some(0));
        assert_eq!(iso_seconds("1:04"), None);
    }

    #[test]
    fn the_best_track_is_used() {
        let track = |l: &str| {
            (
                l.to_string(),
                Captions {
                    lines: vec![(0, l.to_string())],
                },
            )
        };
        let picked = |tracks: &[&str], languages: &[&str]| {
            let languages: Vec<String> = languages.iter().map(|l| (*l).to_string()).collect();
            pick_track(tracks.iter().map(|l| track(l)).collect(), &languages)
                .lines
                .first()
                .map(|l| l.1.clone())
                .unwrap_or_default()
        };
        assert_eq!(picked(&["bn", "en", "hi"], &["en"]), "en");
        assert_eq!(picked(&["bn", "en", "hi"], &["hi", "en"]), "hi");
        assert_eq!(picked(&["hi"], &["en"]), "hi");
        assert_eq!(picked(&["bn"], &["en"]), "");
        assert_eq!(base_language("en-US"), "en");
    }

    #[test]
    fn flat_results_without_a_length_are_dropped() {
        let raw = |json: &str| serde_json::from_str::<Raw>(json).unwrap().into_video();
        assert!(raw(r#"{"id":"AAAAAAAAAAA","title":"youtube video #AAAAAAAAAAA"}"#).is_none());
        let video = raw(r#"{"id":"x","title":"t","channel":null,"uploader":"u","duration":335.0,"view_count":5,"upload_date":"20180907"}"#).unwrap();
        assert_eq!(
            (
                video.seconds,
                video.channel.as_str(),
                video.uploaded.as_deref()
            ),
            (335, "u", Some("2018-09-07"))
        );
    }

    /// Answers each connection with the next (status, body) and returns the request heads.
    fn serve(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|(status, body)| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut head = String::new();
                    for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                        let line = line.unwrap();
                        if line.is_empty() {
                            break;
                        }
                        head.push_str(&line);
                        head.push('\n');
                    }
                    write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                    head
                })
                .collect()
        });
        (base, handle)
    }

    #[test]
    fn api_search_books_quota_and_keeps_the_order() {
        let search = r#"{"items":[{"id":{"videoId":"bbb"}},{"id":{"videoId":"aaa"}}]}"#;
        let videos = r#"{"items":[
            {"id":"aaa","snippet":{"title":"A","channelTitle":"NPTEL","channelId":"c","publishedAt":"2020-01-02T00:00:00Z","defaultAudioLanguage":"en-IN","liveBroadcastContent":"none"},"contentDetails":{"duration":"PT10M"},"statistics":{"viewCount":"12","likeCount":"3"}},
            {"id":"bbb","snippet":{"title":"B","channelTitle":"X"},"contentDetails":{"duration":"PT1M1S"},"statistics":{}}]}"#;
        let (base, server) = serve(vec![(200, search), (200, videos)]);
        let cache = Cache::in_memory().unwrap();
        let found = DataApi::at(base, &cache)
            .search("caste & class", 10)
            .unwrap();
        assert_eq!(
            found.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            ["bbb", "aaa"]
        );
        assert_eq!(
            (
                found[1].seconds,
                found[1].views,
                found[1].language.as_deref()
            ),
            (600, Some(12), Some("en"))
        );
        assert_eq!(found[0].views, None);
        assert_eq!(cache.searches_used(Utc::now()).unwrap(), 1);
        let heads = server.join().unwrap();
        assert!(heads[0].to_lowercase().contains("x-goog-api-key: test-key"));
        assert!(
            !heads[0].lines().next().unwrap().contains("test-key"),
            "the key must not be in the address"
        );
        assert!(heads[0].contains("q=caste%20%26%20class"), "{}", heads[0]);
    }

    #[test]
    fn api_quota_answer_becomes_a_quota_error() {
        let (base, server) = serve(vec![(
            403,
            r#"{"error":{"message":"used up","errors":[{"reason":"quotaExceeded"}]}}"#,
        )]);
        let cache = Cache::in_memory().unwrap();
        assert!(matches!(
            DataApi::at(base, &cache).search("x", 5),
            Err(Error::QuotaExhausted { .. })
        ));
        server.join().unwrap();
    }
}
