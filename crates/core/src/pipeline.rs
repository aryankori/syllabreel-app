//! Joins the steps: search, shortlist, check captions, rank.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use crate::{
    Candidate, Error, Pick, Result, Syllabus, Topic, Video,
    cache::Cache,
    coverage::{self, Corpus, Transcript},
    query::queries,
    rank::{self, Rules},
    source::{Checked, DataApi, Search, YtDlp},
    text::terms,
};

const SEARCH_DAYS: i64 = 14;
const VIDEO_DAYS: i64 = 14;
const RESULTS_PER_SEARCH: u32 = 10;
/// Videos per yt-dlp process. One process for several videos saves its start-up time.
const BATCH: usize = 6;

pub struct Pipeline<'a> {
    cache: &'a Cache,
    api: Option<DataApi<'a>>,
    ytdlp: YtDlp,
    /// Set when the API's daily limit is reached, so the rest of the run skips it.
    api_spent: AtomicBool,
    /// Programs run at the same time. Each yt-dlp takes roughly 100 MB of memory.
    pub jobs: usize,
    /// Videos per topic whose captions are checked.
    pub shortlist: usize,
    /// Told about each step, for a progress line.
    pub progress: &'a (dyn Fn(&str) + Sync),
}

impl<'a> Pipeline<'a> {
    pub fn new(cache: &'a Cache, api_key: Option<String>, language: &str) -> Self {
        Pipeline {
            cache,
            api: api_key
                .filter(|k| !k.trim().is_empty())
                .map(|k| DataApi::new(k, language, cache)),
            ytdlp: YtDlp::default(),
            api_spent: AtomicBool::new(false),
            jobs: 3,
            shortlist: 4,
            progress: &|_| {},
        }
    }

    /// Scored videos for one topic, best first.
    pub fn find(&self, topic: &Topic, course: &str, rules: &Rules) -> Result<Vec<Candidate>> {
        let syllabus = Syllabus {
            course: course.to_string(),
            topics: vec![topic.clone()],
        };
        let ids = self.shortlists(&syllabus.topics, course, rules)?;
        let checked = self.check(&ids, rules)?;
        let mut found = Judge::new(&syllabus, &checked, rules)
            .all(&ids, |video| rank::allowed(video, rules))
            .pop()
            .unwrap_or_default();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(found)
    }

    /// One pick and one backup for every topic.
    pub fn rank(&self, syllabus: &Syllabus, rules: &Rules) -> Result<Vec<Pick>> {
        let ids = self.shortlists(&syllabus.topics, &syllabus.course, rules)?;
        let checked = self.check(&ids, rules)?;
        let judge = Judge::new(syllabus, &checked, rules);
        let found = judge.all(&ids, |video| rank::allowed(video, rules));
        Ok(rank::choose(&syllabus.topics, found, |topic, video| {
            judge.one(topic, &video.id).filter(|c| c.coverage.is_some())
        }))
    }

    /// Scores given videos for each topic, for example a list made by hand.
    pub fn score_videos(
        &self,
        syllabus: &Syllabus,
        ids: &[Vec<String>],
        rules: &Rules,
    ) -> Result<Vec<Vec<Candidate>>> {
        let checked = self.check(ids, rules)?;
        Ok(Judge::new(syllabus, &checked, rules).all(ids, |_| true))
    }

    /// The most promising videos per topic, from search results alone.
    fn shortlists(
        &self,
        topics: &[Topic],
        course: &str,
        rules: &Rules,
    ) -> Result<Vec<Vec<String>>> {
        let jobs: Vec<(usize, String)> = topics
            .iter()
            .enumerate()
            .flat_map(|(i, t)| queries(t, course).into_iter().map(move |q| (i, q)))
            .collect();
        let done = AtomicUsize::new(0);
        let results = parallel(&jobs, self.jobs, |(_, query)| {
            let found = self.search(query);
            (self.progress)(&format!(
                "search {}/{}",
                done.fetch_add(1, Ordering::Relaxed) + 1,
                jobs.len()
            ));
            found
        });
        // A few failed searches are bearable, all of them are not.
        let failed = results.iter().filter(|r| r.is_err()).count();
        if failed == results.len() {
            return Err(results
                .into_iter()
                .find_map(std::result::Result::err)
                .unwrap_or(Error::NoTopics));
        }
        if failed > 0 {
            (self.progress)(&format!("{failed} of {} searches failed", jobs.len()));
        }
        let mut lists: Vec<Vec<(f64, Video)>> = vec![Vec::new(); topics.len()];
        for ((topic, _), videos) in jobs.iter().zip(results) {
            for (position, video) in videos.unwrap_or_default().into_iter().enumerate() {
                let list = &mut lists[*topic];
                if rank::allowed(&video, rules) && list.iter().all(|(_, v)| v.id != video.id) {
                    list.push((
                        rank::first_look(&topics[*topic], &video, position, rules),
                        video,
                    ));
                }
            }
        }
        Ok(lists
            .into_iter()
            .map(|mut list| {
                list.sort_by(|a, b| b.0.total_cmp(&a.0));
                list.truncate(self.shortlist);
                list.into_iter().map(|(_, video)| video.id).collect()
            })
            .collect())
    }

    /// Cached results first, then the Data API while its limit lasts, then yt-dlp.
    fn search(&self, query: &str) -> Result<Vec<Video>> {
        if let Some(hit) = self.cache.get::<Vec<Video>>("search", query, SEARCH_DAYS)? {
            return Ok(hit);
        }
        if let Some(api) = self
            .api
            .as_ref()
            .filter(|_| !self.api_spent.load(Ordering::Relaxed))
        {
            match api.search(query, RESULTS_PER_SEARCH) {
                Ok(videos) => {
                    self.cache.put("search", query, &videos)?;
                    return Ok(videos);
                }
                Err(e) => {
                    if !self.api_spent.swap(true, Ordering::Relaxed) {
                        (self.progress)(&format!("{e}. Searching with yt-dlp instead"));
                    }
                }
            }
        }
        let videos = self.ytdlp.search(query, RESULTS_PER_SEARCH)?;
        if !videos.is_empty() {
            self.cache.put("search", query, &videos)?;
        }
        Ok(videos)
    }

    fn check(&self, lists: &[Vec<String>], rules: &Rules) -> Result<BTreeMap<String, Checked>> {
        let ids: BTreeSet<&String> = lists.iter().flatten().collect();
        let key = |id: &str| format!("{id} {}", rules.languages.join(","));
        let mut checked = BTreeMap::new();
        let mut missing = Vec::new();
        for id in ids {
            match self.cache.get::<Checked>("checked", &key(id), VIDEO_DAYS)? {
                Some(hit) => drop(checked.insert(id.clone(), hit)),
                None => missing.push(id.clone()),
            }
        }
        let batches: Vec<&[String]> = missing.chunks(BATCH).collect();
        let done = AtomicUsize::new(0);
        let results = parallel(&batches, self.jobs, |batch| {
            let found = self.ytdlp.check(batch, &rules.languages);
            let n = done.fetch_add(batch.len(), Ordering::Relaxed) + batch.len();
            (self.progress)(&format!("captions {n}/{}", missing.len()));
            found
        });
        let mut blocked = 0;
        let mut last_error = None;
        for result in results {
            match result {
                Ok(videos) => {
                    for c in videos {
                        if c.blocked {
                            blocked += 1;
                        } else {
                            self.cache.put("checked", &key(&c.video.id), &c)?;
                        }
                        checked.insert(c.video.id.clone(), c);
                    }
                }
                Err(e) => last_error = Some(e),
            }
        }
        if let Some(e) = last_error {
            if checked.is_empty() {
                return Err(e);
            }
            (self.progress)(&format!("some videos could not be checked: {e}"));
        }
        if blocked > 0 {
            (self.progress)(&format!(
                "YouTube refused the captions of {blocked} videos for now. Run again later to check them"
            ));
        }
        Ok(checked)
    }
}

/// Scores videos against topics, once everything about them is known.
struct Judge<'a> {
    topics: &'a [Topic],
    checked: &'a BTreeMap<String, Checked>,
    transcripts: HashMap<&'a str, Transcript>,
    corpus: Corpus,
    /// How much each video sounds like the course, 0 to 1.
    context: HashMap<&'a str, f64>,
    rules: &'a Rules,
}

impl<'a> Judge<'a> {
    fn new(
        syllabus: &'a Syllabus,
        checked: &'a BTreeMap<String, Checked>,
        rules: &'a Rules,
    ) -> Self {
        let transcripts: HashMap<&str, Transcript> = checked
            .iter()
            .filter(|(_, c)| !c.captions.is_empty())
            .map(|(id, c)| (id.as_str(), Transcript::new(&c.captions)))
            .collect();
        let corpus = Corpus::new(transcripts.values());
        // The words of the whole syllabus, and how many of them each video uses. The
        // middle video is the yardstick, so the syllabus may be long or short.
        let words: BTreeSet<String> = std::iter::once(terms(&syllabus.course))
            .chain(
                syllabus
                    .topics
                    .iter()
                    .map(|t| terms(&format!("{} {}", t.title, t.subtopics.join(" ")))),
            )
            .flatten()
            .collect();
        let words: Vec<String> = words.into_iter().collect();
        let known: HashMap<&str, usize> = transcripts
            .iter()
            .map(|(id, t)| (*id, t.known_words(&words)))
            .collect();
        let mut sorted: Vec<usize> = known.values().copied().collect();
        sorted.sort_unstable();
        let middle = sorted.get(sorted.len() / 2).copied().unwrap_or(0).max(1);
        let context = known
            .into_iter()
            .map(|(id, n)| (id, (n as f64 / middle as f64).min(1.0)))
            .collect();
        Judge {
            topics: &syllabus.topics,
            checked,
            transcripts,
            corpus,
            context,
            rules,
        }
    }

    fn one(&self, topic: &Topic, id: &str) -> Option<Candidate> {
        let video = &self.checked.get(id)?.video;
        let coverage = self
            .transcripts
            .get(id)
            .and_then(|t| coverage::score(topic, t, &self.corpus));
        // Nothing is known about the field of a video without captions: no reward, small loss.
        let context = self.context.get(id).copied().unwrap_or(0.75);
        Some(rank::candidate(topic, video, coverage, context, self.rules))
    }

    fn all(&self, ids: &[Vec<String>], keep: impl Fn(&Video) -> bool) -> Vec<Vec<Candidate>> {
        self.topics
            .iter()
            .zip(ids)
            .map(|(topic, ids)| {
                ids.iter()
                    .filter(|id| self.checked.get(*id).is_some_and(|c| keep(&c.video)))
                    .filter_map(|id| self.one(topic, id))
                    .collect()
            })
            .collect()
    }
}

/// Runs `work` over all items on a few threads and keeps the order.
fn parallel<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..threads.clamp(1, items.len().max(1)) {
            scope.spawn(|| {
                while let Some((i, item)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    items.get(i).map(|item| (i, item))
                } {
                    let result = work(item);
                    results
                        .lock()
                        .expect("no worker panics while holding the lock")[i] = Some(result);
                }
            });
        }
    });
    results
        .into_inner()
        .expect("all workers are done")
        .into_iter()
        .map(|r| r.expect("every item was worked on"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_keeps_the_order() {
        let items: Vec<u32> = (0..50).collect();
        assert_eq!(
            parallel(&items, 4, |n| n * 2),
            items.iter().map(|n| n * 2).collect::<Vec<_>>()
        );
        assert!(parallel(&[] as &[u32], 4, |n| *n).is_empty());
    }
}
