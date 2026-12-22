//! Fits the watch time to the days before the exam and lays out each day.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};

use crate::{Day, Error, Pick, Plan, Result, Slot, Totals, text::at_speed};

/// How much time there is.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub exam: NaiveDate,
    /// First day of watching. The exam day itself is never used.
    pub start: NaiveDate,
    pub hours_per_day: f64,
    /// Playback speed the plan is made for.
    pub speed: f64,
}

impl Budget {
    pub fn check(&self) -> Result<()> {
        if self.exam <= self.start {
            return Err(Error::Invalid(format!(
                "no days left: the exam is on {} and the plan starts on {}",
                self.exam, self.start
            )));
        }
        if !(0.1..=16.0).contains(&self.hours_per_day) {
            return Err(Error::Invalid(
                "hours per day must be between 0.1 and 16".into(),
            ));
        }
        if !(0.5..=3.0).contains(&self.speed) {
            return Err(Error::Invalid("speed must be between 0.5 and 3".into()));
        }
        if self.days() > 730 {
            return Err(Error::Invalid(
                "the exam is more than two years away".into(),
            ));
        }
        Ok(())
    }

    pub fn days(&self) -> u32 {
        (self.exam - self.start).num_days().max(0) as u32
    }

    fn day_seconds(&self) -> u32 {
        (self.hours_per_day * 3600.0).round() as u32
    }

    /// Seconds on the clock over all days.
    pub fn available(&self) -> u32 {
        self.days() * self.day_seconds()
    }

    /// Seconds of video that fit at the chosen speed.
    pub fn video_seconds(&self) -> u32 {
        (f64::from(self.available()) * self.speed) as u32
    }
}

/// A shorter backup replaces the main video if it scores at least this share of it.
const SWAP_QUALITY: f64 = 0.8;

pub fn plan(course: &str, mut picks: Vec<Pick>, budget: &Budget) -> Result<Plan> {
    budget.check()?;
    let available = budget.available();
    let full: u32 = own_videos(&picks).map(|(_, s)| s).sum();

    let shortened = if at_speed(full, budget.speed) > available {
        swap_for_shorter(&mut picks, budget)
    } else {
        Vec::new()
    };
    let optional = drop_until_it_fits(&picks, budget);

    let watch: Vec<(usize, u32)> = own_videos(&picks)
        .filter(|(i, _)| !optional.contains(i))
        .collect();
    let days = lay_out(&picks, &watch, budget);
    let total: u32 = own_videos(&picks).map(|(_, s)| s).sum();
    let totals = Totals {
        seconds_1x: total,
        seconds_1_25x: at_speed(total, 1.25),
        seconds_1_5x: at_speed(total, 1.5),
        seconds_2x: at_speed(total, 2.0),
        days: budget.days(),
        available,
        planned: days
            .iter()
            .flat_map(|d| &d.slots)
            .map(|s| s.clock_seconds)
            .sum(),
    };
    Ok(Plan {
        course: course.to_string(),
        exam: budget.exam.to_string(),
        hours_per_day: budget.hours_per_day,
        speed: budget.speed,
        picks,
        optional,
        shortened,
        totals,
        days,
    })
}

/// Topic index and length for every video that is watched for the first time.
fn own_videos(picks: &[Pick]) -> impl Iterator<Item = (usize, u32)> + '_ {
    picks
        .iter()
        .enumerate()
        .filter(|(_, p)| p.shared_with.is_none())
        .filter_map(|(i, p)| Some((i, p.main.as_ref()?.video.seconds)))
}

/// Trades long main videos for shorter backups of similar quality, the biggest
/// saving first, until the time fits.
fn swap_for_shorter(picks: &mut [Pick], budget: &Budget) -> Vec<usize> {
    let shared: Vec<usize> = picks.iter().filter_map(|p| p.shared_with).collect();
    let mut savings: Vec<(u32, usize)> = picks
        .iter()
        .enumerate()
        .filter(|(i, p)| p.shared_with.is_none() && !shared.contains(i))
        .filter_map(|(i, p)| {
            let (main, backup) = (p.main.as_ref()?, p.backup.as_ref()?);
            let saved = main.video.seconds.checked_sub(backup.video.seconds)?;
            (saved > 120 && backup.score >= SWAP_QUALITY * main.score).then_some((saved, i))
        })
        .collect();
    savings.sort_by(|a, b| b.cmp(a));
    let mut swapped = Vec::new();
    for (_, i) in savings {
        let total: u32 = own_videos(picks).map(|(_, s)| s).sum();
        if at_speed(total, budget.speed) <= budget.available() {
            break;
        }
        let pick = &mut picks[i];
        std::mem::swap(&mut pick.main, &mut pick.backup);
        swapped.push(i);
    }
    swapped.sort_unstable();
    swapped
}

/// Marks topics as optional, the least value per minute first, until the rest fits.
/// Then takes back whatever still fits into the gap, the most valuable first.
fn drop_until_it_fits(picks: &[Pick], budget: &Budget) -> Vec<usize> {
    // The value of a video counts every topic it is used for.
    let mut value: BTreeMap<usize, f64> = BTreeMap::new();
    for (i, pick) in picks.iter().enumerate() {
        let Some(main) = &pick.main else { continue };
        let importance =
            f64::from(pick.topic.weight) * if pick.topic.important { 2.0 } else { 1.0 };
        *value.entry(pick.shared_with.unwrap_or(i)).or_default() += importance * main.score;
    }
    let room = budget.video_seconds();
    let mut kept: Vec<(usize, u32)> = own_videos(picks).collect();
    kept.sort_by(|a, b| (value[&b.0] / f64::from(b.1)).total_cmp(&(value[&a.0] / f64::from(a.1))));
    let mut dropped: Vec<(usize, u32)> = Vec::new();
    while kept.iter().map(|k| k.1).sum::<u32>() > room {
        dropped.extend(kept.pop());
    }
    let mut free = room - kept.iter().map(|k| k.1).sum::<u32>();
    dropped.sort_by(|a, b| value[&b.0].total_cmp(&value[&a.0]));
    dropped.retain(|(_, seconds)| {
        let fits = *seconds <= free;
        if fits {
            free -= seconds;
        }
        !fits
    });
    let dropped: Vec<usize> = dropped.into_iter().map(|d| d.0).collect();
    (0..picks.len())
        .filter(|i| dropped.contains(&picks[*i].shared_with.unwrap_or(*i)))
        .collect()
}

/// Fills the days in course order. A video that does not fit into the rest of a
/// day moves to the next one if there is time to spare, and is split if not.
fn lay_out(picks: &[Pick], watch: &[(usize, u32)], budget: &Budget) -> Vec<Day> {
    let capacity = f64::from(budget.day_seconds()) * budget.speed;
    let mut slack =
        capacity * f64::from(budget.days()) - watch.iter().map(|w| f64::from(w.1)).sum::<f64>();
    let mut days: Vec<Vec<Slot>> = vec![Vec::new(); budget.days() as usize];
    let (mut day, mut used) = (0, 0.0);
    for (topic, seconds) in watch {
        let video_id = picks[*topic]
            .main
            .as_ref()
            .map(|c| c.video.id.clone())
            .unwrap_or_default();
        let length = f64::from(*seconds);
        let left = capacity - used;
        if length > left && length <= capacity && left <= slack {
            slack -= left;
            (day, used) = (day + 1, 0.0);
        }
        let mut from = 0.0;
        while length - from > 0.5 && day < days.len() {
            let piece = (length - from).min(capacity - used);
            if piece > 0.5 {
                let to = from + piece;
                days[day].push(Slot {
                    topic: *topic,
                    video_id: video_id.clone(),
                    from: from.round() as u32,
                    to: to.round() as u32,
                    clock_seconds: (piece / budget.speed).round() as u32,
                });
                from = to;
                used += piece;
            }
            if capacity - used <= 0.5 {
                (day, used) = (day + 1, 0.0);
            }
        }
    }
    days.into_iter()
        .enumerate()
        .filter(|(_, slots)| !slots.is_empty())
        .map(|(i, slots)| Day {
            date: (budget.start + Days::new(i as u64)).to_string(),
            slots,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Candidate, Topic, Video};

    fn budget(days: u64, hours: f64, speed: f64) -> Budget {
        let start: NaiveDate = "2027-01-04".parse().unwrap();
        Budget {
            exam: start + Days::new(days),
            start,
            hours_per_day: hours,
            speed,
        }
    }

    fn found(id: &str, minutes: u32, score: f64) -> Candidate {
        Candidate {
            video: Video {
                id: id.into(),
                seconds: minutes * 60,
                ..Default::default()
            },
            score,
            coverage: None,
        }
    }

    fn pick(id: &str, minutes: u32, score: f64) -> Pick {
        Pick {
            topic: Topic::new(id),
            main: Some(found(id, minutes, score)),
            backup: None,
            shared_with: None,
        }
    }

    /// Every kept video is watched from start to end, in order, without gaps, and
    /// no day is longer than allowed.
    fn check(plan: &Plan, budget: &Budget) {
        let slots: Vec<&Slot> = plan.days.iter().flat_map(|d| &d.slots).collect();
        for (i, p) in plan.picks.iter().enumerate().filter(|(i, p)| {
            p.shared_with.is_none() && p.main.is_some() && !plan.optional.contains(i)
        }) {
            let mine: Vec<_> = slots.iter().filter(|s| s.topic == i).collect();
            assert_eq!(mine.first().unwrap().from, 0);
            assert_eq!(
                mine.last().unwrap().to,
                p.main.as_ref().unwrap().video.seconds
            );
            assert!(mine.windows(2).all(|w| w[0].to == w[1].from));
        }
        assert!(
            slots.windows(2).all(|w| w[0].topic <= w[1].topic),
            "course order"
        );
        for day in &plan.days {
            assert!(
                day.slots.iter().map(|s| s.clock_seconds).sum::<u32>() <= budget.day_seconds() + 1
            );
            assert!(day.date.as_str() < plan.exam.as_str());
        }
    }

    #[test]
    fn everything_fits_and_videos_stay_whole() {
        let b = budget(3, 1.0, 1.0);
        let plan = plan(
            "c",
            vec![pick("a", 40, 0.8), pick("b", 30, 0.8), pick("c", 20, 0.8)],
            &b,
        )
        .unwrap();
        check(&plan, &b);
        assert!(plan.optional.is_empty());
        assert_eq!(
            plan.days.iter().map(|d| d.slots.len()).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(plan.totals.seconds_1x, 90 * 60);
        assert_eq!(plan.totals.seconds_1_5x, 60 * 60);
    }

    #[test]
    fn a_tight_plan_splits_videos() {
        let b = budget(2, 1.0, 1.0);
        let plan = plan(
            "c",
            vec![pick("a", 40, 0.8), pick("b", 40, 0.8), pick("c", 40, 0.8)],
            &b,
        )
        .unwrap();
        check(&plan, &b);
        assert!(plan.optional.is_empty());
        assert_eq!(plan.totals.planned, 7_200);
    }

    #[test]
    fn speed_makes_room() {
        let picks = vec![pick("a", 60, 0.8), pick("b", 60, 0.8), pick("c", 60, 0.8)];
        assert_eq!(
            plan("c", picks.clone(), &budget(2, 1.0, 1.0))
                .unwrap()
                .optional
                .len(),
            1
        );
        let b = budget(2, 1.0, 1.5);
        let fast = plan("c", picks, &b).unwrap();
        check(&fast, &b);
        assert!(fast.optional.is_empty());
    }

    #[test]
    fn over_budget_swaps_first_then_drops_the_least_useful() {
        let b = budget(1, 1.0, 1.0);
        let mut long = pick("long", 50, 0.80);
        long.backup = Some(found("short", 20, 0.75));
        let mut key = pick("key", 30, 0.7);
        key.topic.important = true;
        let plan = plan("c", vec![long, key, pick("extra", 25, 0.5)], &b).unwrap();
        check(&plan, &b);
        assert_eq!(plan.shortened, [0]);
        assert_eq!(plan.picks[0].main.as_ref().unwrap().video.id, "short");
        assert_eq!(plan.optional, [2]);
    }

    #[test]
    fn a_shared_video_counts_once() {
        let b = budget(1, 1.0, 1.0);
        let mut second = pick("a", 50, 0.8);
        second.shared_with = Some(0);
        let plan = plan("c", vec![pick("a", 50, 0.8), second], &b).unwrap();
        check(&plan, &b);
        assert_eq!(plan.totals.seconds_1x, 50 * 60);
        assert!(plan.optional.is_empty());
    }

    #[test]
    fn impossible_dates_are_refused() {
        assert!(plan("c", vec![], &budget(0, 1.0, 1.0)).is_err());
        assert!(plan("c", vec![], &budget(5, 0.0, 1.0)).is_err());
        assert!(plan("c", vec![], &budget(5, 1.0, 9.0)).is_err());
    }
}
