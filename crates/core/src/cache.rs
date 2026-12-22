//! One SQLite file that remembers searches, video details and captions, and
//! counts Data API searches so that a run can never pass the daily limit.
//!
//! Nothing is kept longer than 30 days: YouTube's API policies ask for stored
//! API data to be refreshed or deleted within that time.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{Error, Result};

/// `search.list` calls a project may make per day.
pub const DAILY_SEARCHES: u32 = 100;
const KEEP_DAYS: i64 = 30;

pub struct Cache {
    db: Mutex<Connection>,
}

impl Cache {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| Error::Read {
                path: dir.display().to_string(),
                source,
            })?;
        }
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(db: Connection) -> Result<Self> {
        // The CLI and the MCP server may use the file at the same time.
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        use_wal(&db)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS entry (
                 kind TEXT NOT NULL, key TEXT NOT NULL, body TEXT NOT NULL, stored INTEGER NOT NULL,
                 PRIMARY KEY (kind, key)
             );
             CREATE TABLE IF NOT EXISTS searches (day TEXT PRIMARY KEY, used INTEGER NOT NULL);",
        )?;
        db.execute(
            "DELETE FROM entry WHERE stored < ?1",
            [(Utc::now() - Duration::days(KEEP_DAYS)).timestamp()],
        )?;
        Ok(Cache { db: Mutex::new(db) })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic in another thread cannot leave a half-written row behind, so the lock is still good.
        self.db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The stored value, if there is one that is younger than `max_days`.
    pub fn get<T: DeserializeOwned>(
        &self,
        kind: &str,
        key: &str,
        max_days: i64,
    ) -> Result<Option<T>> {
        let oldest = (Utc::now() - Duration::days(max_days)).timestamp();
        let body: Option<String> = self
            .db()
            .query_row(
                "SELECT body FROM entry WHERE kind = ?1 AND key = ?2 AND stored >= ?3",
                params![kind, key, oldest],
                |r| r.get(0),
            )
            .optional()?;
        // A row from an older version with another shape counts as missing.
        Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
    }

    pub fn put<T: Serialize>(&self, kind: &str, key: &str, value: &T) -> Result<()> {
        let body = serde_json::to_string(value)?;
        self.db().execute(
            "INSERT OR REPLACE INTO entry (kind, key, body, stored) VALUES (?1, ?2, ?3, ?4)",
            params![kind, key, body, Utc::now().timestamp()],
        )?;
        Ok(())
    }

    /// Books one Data API search for today, or fails when the day's limit is reached.
    pub fn take_search(&self, now: DateTime<Utc>) -> Result<u32> {
        let day = pacific_day(now).to_string();
        let used: Option<u32> = self
            .db()
            .query_row(
                "INSERT INTO searches (day, used) VALUES (?1, 1)
                 ON CONFLICT (day) DO UPDATE SET used = used + 1 WHERE used < ?2
                 RETURNING used",
                params![day, DAILY_SEARCHES],
                |r| r.get(0),
            )
            .optional()?;
        used.ok_or(Error::QuotaExhausted {
            limit: DAILY_SEARCHES,
        })
    }

    pub fn searches_used(&self, now: DateTime<Utc>) -> Result<u32> {
        let day = pacific_day(now).to_string();
        Ok(self
            .db()
            .query_row("SELECT used FROM searches WHERE day = ?1", [day], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0))
    }
}

/// Switches a new file to write-ahead logging. SQLite does not wait for other
/// connections here, whatever the busy timeout, so two programs that open a new
/// cache at the same moment need a few tries.
fn use_wal(db: &Connection) -> Result<()> {
    let mut tries = 0;
    loop {
        match db.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0)) {
            Ok(_) => return Ok(()),
            Err(e)
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                    && tries < 100 =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Where the CLI and the MCP server keep the cache: `SYLLABREEL_CACHE` if it is
/// set, else the user's cache folder.
pub fn default_path() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    set("SYLLABREEL_CACHE").or_else(|| {
        let folder = set("LOCALAPPDATA")
            .or_else(|| set("XDG_CACHE_HOME"))
            .or_else(|| Some(set("HOME")?.join(".cache")))?;
        Some(folder.join("syllabreel").join("cache.sqlite"))
    })
}

/// The date in California, where the API's day starts and ends. Daylight saving
/// runs from the second Sunday of March to the first Sunday of November, 2 am.
fn pacific_day(now: DateTime<Utc>) -> NaiveDate {
    let year = now.year();
    let sunday = |month, nth| {
        NaiveDate::from_weekday_of_month_opt(year, month, Weekday::Sun, nth)
            .expect("month has that Sunday")
    };
    // 2 am standard time is 10:00 UTC, 2 am daylight time is 09:00 UTC.
    let from = sunday(3, 2)
        .and_hms_opt(10, 0, 0)
        .expect("valid time")
        .and_utc();
    let to = sunday(11, 1)
        .and_hms_opt(9, 0, 0)
        .expect("valid time")
        .and_utc();
    let offset = if now >= from && now < to { 7 } else { 8 };
    (now - Duration::hours(offset)).date_naive()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn the_api_day_follows_california() {
        assert_eq!(
            pacific_day(utc("2026-12-22T07:59:00Z")).to_string(),
            "2026-12-21"
        );
        assert_eq!(
            pacific_day(utc("2026-12-22T08:00:00Z")).to_string(),
            "2026-12-22"
        );
        assert_eq!(
            pacific_day(utc("2026-07-01T06:59:00Z")).to_string(),
            "2026-06-30"
        );
        assert_eq!(
            pacific_day(utc("2026-07-01T07:00:00Z")).to_string(),
            "2026-07-01"
        );
    }

    #[test]
    fn the_hundredth_search_is_the_last() {
        let cache = Cache::in_memory().unwrap();
        let now = utc("2026-12-22T12:00:00Z");
        for n in 1..=DAILY_SEARCHES {
            assert_eq!(cache.take_search(now).unwrap(), n);
        }
        assert!(matches!(
            cache.take_search(now),
            Err(Error::QuotaExhausted { limit: 100 })
        ));
        assert_eq!(cache.searches_used(now).unwrap(), 100);
        assert_eq!(cache.take_search(now + Duration::days(1)).unwrap(), 1);
    }

    #[test]
    fn many_can_open_a_new_cache_at_once() {
        for round in 0..5 {
            let path = std::env::temp_dir().join(format!(
                "syllabreel-test-{}-{round}.sqlite",
                std::process::id()
            ));
            std::thread::scope(|scope| {
                for n in 0..8 {
                    let path = &path;
                    scope.spawn(move || {
                        Cache::open(path)
                            .unwrap()
                            .put("run", &n.to_string(), &n)
                            .unwrap()
                    });
                }
            });
            assert_eq!(
                Cache::open(&path)
                    .unwrap()
                    .get::<i32>("run", "7", 1)
                    .unwrap(),
                Some(7)
            );
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
        }
    }

    #[test]
    fn old_entries_are_not_served() {
        let cache = Cache::in_memory().unwrap();
        cache.put("search", "a", &vec![1, 2]).unwrap();
        assert_eq!(
            cache.get::<Vec<i32>>("search", "a", 14).unwrap(),
            Some(vec![1, 2])
        );
        cache
            .db()
            .execute("UPDATE entry SET stored = stored - 15 * 86400", [])
            .unwrap();
        assert_eq!(cache.get::<Vec<i32>>("search", "a", 14).unwrap(), None);
    }
}
