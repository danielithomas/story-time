//! The writing log: word-count snapshots in `.story-time/history.csv`, and what they add up to.
//!
//! A snapshot is taken whenever a command measures the vault, and only for what changed. Each
//! row is keyed by what was measured: a book's ID, or a scratchpad's (its project's ID, or
//! `scratchpad` for the vault's), so a renamed book or project keeps its history. Words written on a day are the net change between
//! snapshots, so words written on a day when nothing was measured count towards the next day that
//! is. The file lives in the vault, so it is backed up and synced with everything else.
//!
//! Logs started before IDs have the header `timestamp,project,words`. Rows are read by position,
//! so those logs read the same.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime};

use crate::copies::could_be_copy;

const HEADER: &str = "timestamp,id,words";
const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Snapshot {
    pub at: NaiveDateTime,
    /// What was measured, as [`crate::project::Book::log_key`] or
    /// [`crate::scratchpad::Scratchpad::log_key`] gives it.
    pub key: String,
    pub words: u64,
}

#[derive(Debug, Default)]
pub struct History {
    snapshots: Vec<Snapshot>,
}

/// The second copies of the log at `path`, by name.
fn copies_of(path: &Path) -> Vec<PathBuf> {
    let name = |path: &Path| Some(path.file_stem()?.to_str()?.to_string());
    let (Some(dir), Some(log)) = (path.parent(), name(path)) else {
        return Vec::new();
    };
    let mut copies: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|other| other.extension() == path.extension())
        .filter(|other| name(other).is_some_and(|name| could_be_copy(&name, &log)))
        .collect();
    copies.sort();
    copies
}

impl History {
    /// Loads the log; a missing file is an empty log, and unreadable lines are skipped. When two
    /// computers add to the log at once, cloud storage keeps one computer's lines in a second copy
    /// beside it (see [`crate::copies`]). Those count too, each line once, as git's merge of the
    /// two would have it; the copies are only read.
    pub fn load(path: &Path) -> Result<History> {
        let mut snapshots = Vec::new();
        for path in [path.to_path_buf()].into_iter().chain(copies_of(path)) {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
            };
            let known: HashSet<Snapshot> = snapshots.iter().cloned().collect();
            let lines = text.lines().filter_map(parse_line);
            snapshots.extend(lines.filter(|snapshot| !known.contains(snapshot)));
        }
        snapshots.sort_by_key(|snapshot| snapshot.at);
        Ok(History { snapshots })
    }

    pub fn latest(&self, key: &str) -> Option<u64> {
        self.snapshots
            .iter()
            .rev()
            .find(|s| s.key == key)
            .map(|s| s.words)
    }

    /// Appends a snapshot for each key whose count differs from its last one, and returns how
    /// many were written.
    pub fn record(
        &mut self,
        path: &Path,
        at: NaiveDateTime,
        counts: &[(String, u64)],
    ) -> Result<usize> {
        let fresh = self.changes(at, counts);
        let written = fresh.len();
        self.append(path, fresh)?;
        Ok(written)
    }

    /// Appends snapshots to the log, which is never rewritten. Rows needn't be in time order:
    /// loading sorts them.
    pub fn append(&mut self, path: &Path, fresh: Vec<Snapshot>) -> Result<()> {
        if fresh.is_empty() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let is_new = !path.exists();
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        let mut lines = String::new();
        if is_new {
            lines.push_str(HEADER);
            lines.push('\n');
        }
        for snapshot in &fresh {
            lines.push_str(&format!(
                "{},{},{}\n",
                snapshot.at.format(TIME_FORMAT),
                snapshot.key,
                snapshot.words
            ));
        }
        file.write_all(lines.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
        self.snapshots.extend(fresh);
        self.snapshots.sort_by_key(|snapshot| snapshot.at);
        Ok(())
    }

    /// Of readings taken in the past, such as the counts in a bookshelf's git history, those that
    /// add something: a reading whose count differs from what the log says its key had at that
    /// moment, counting the readings kept before it. Oldest first; nothing is written.
    pub fn missing(&self, readings: &[Snapshot]) -> Vec<Snapshot> {
        let mut readings = readings.to_vec();
        readings.sort_by_key(|reading| reading.at);
        let mut log = self.snapshots.clone();
        let mut kept = Vec::new();
        for reading in readings {
            let place = log.partition_point(|snapshot| snapshot.at <= reading.at);
            let count = log[..place]
                .iter()
                .rev()
                .find(|snapshot| snapshot.key == reading.key)
                .map(|snapshot| snapshot.words);
            if count != Some(reading.words) {
                log.insert(place, reading.clone());
                kept.push(reading);
            }
        }
        kept
    }

    /// The log with these snapshots added, without writing anything.
    pub fn with(&self, more: &[Snapshot]) -> History {
        let mut snapshots = self.snapshots.clone();
        snapshots.extend_from_slice(more);
        snapshots.sort_by_key(|snapshot| snapshot.at);
        History { snapshots }
    }

    /// The log as it would be with these counts recorded at `at`, without writing anything.
    /// Lets a front end show today's words live while snapshots are written less often.
    pub fn preview(&self, at: NaiveDateTime, counts: &[(String, u64)]) -> History {
        let mut snapshots = self.snapshots.clone();
        snapshots.extend(self.changes(at, counts));
        History { snapshots }
    }

    fn changes(&self, at: NaiveDateTime, counts: &[(String, u64)]) -> Vec<Snapshot> {
        counts
            .iter()
            .filter(|(key, words)| self.latest(key) != Some(*words))
            .map(|(key, words)| Snapshot {
                at,
                key: key.clone(),
                words: *words,
            })
            .collect()
    }

    /// Net words written per day, for one key or all. A key's first snapshot is its starting
    /// point, not words written.
    pub fn daily(&self, key: Option<&str>) -> BTreeMap<NaiveDate, i64> {
        let mut last: HashMap<&str, u64> = HashMap::new();
        let mut days = BTreeMap::new();
        for snapshot in &self.snapshots {
            let previous = last.insert(&snapshot.key, snapshot.words);
            if key.is_some_and(|k| k != snapshot.key) {
                continue;
            }
            let change = previous.map_or(0, |previous| snapshot.words as i64 - previous as i64);
            *days.entry(snapshot.at.date()).or_insert(0) += change;
        }
        days
    }

    pub fn written_on(&self, day: NaiveDate, key: Option<&str>) -> i64 {
        self.daily(key).get(&day).copied().unwrap_or(0)
    }

    /// Consecutive days with words written, ending today, or yesterday if today has none yet.
    pub fn streak(&self, today: NaiveDate) -> u32 {
        let days = self.daily(None);
        let wrote = |day: NaiveDate| days.get(&day).is_some_and(|words| *words > 0);
        let mut day = if wrote(today) {
            today
        } else {
            today.pred_opt().unwrap_or(today)
        };
        let mut streak = 0;
        while wrote(day) {
            streak += 1;
            match day.pred_opt() {
                Some(previous) => day = previous,
                None => break,
            }
        }
        streak
    }
}

fn parse_line(line: &str) -> Option<Snapshot> {
    let mut fields = line.trim().splitn(3, ',');
    let at = NaiveDateTime::parse_from_str(fields.next()?, TIME_FORMAT).ok()?;
    let key = fields.next()?.to_string();
    let words = fields.next()?.parse().ok()?;
    Some(Snapshot { at, key, words })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn at(day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 10, day)
            .unwrap()
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    fn counts(pairs: &[(&str, u64)]) -> Vec<(String, u64)> {
        pairs.iter().map(|(p, w)| (p.to_string(), *w)).collect()
    }

    #[test]
    fn records_only_changes_and_round_trips() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(".story-time/history.csv");
        let mut history = History::load(&path).unwrap();
        assert_eq!(
            history
                .record(&path, at(28, 9), &counts(&[("alpha", 1000), ("beta", 0)]))
                .unwrap(),
            2
        );
        assert_eq!(
            history
                .record(&path, at(28, 21), &counts(&[("alpha", 1500), ("beta", 0)]))
                .unwrap(),
            1
        );
        assert_eq!(
            history
                .record(&path, at(28, 22), &counts(&[("alpha", 1500)]))
                .unwrap(),
            0
        );
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "timestamp,id,words\n2026-10-28T09:00:00,alpha,1000\n2026-10-28T09:00:00,beta,0\n2026-10-28T21:00:00,alpha,1500\n"
        );
        let reloaded = History::load(&path).unwrap();
        assert_eq!(reloaded.latest("alpha"), Some(1500));
        assert_eq!(reloaded.written_on(at(28, 0).date(), None), 500);
    }

    #[test]
    fn counts_the_lines_cloud_storage_kept_apart() {
        let dir = TempDir::new().unwrap();
        let log = |name: &str, rows: &str| {
            fs::write(dir.path().join(name), format!("{HEADER}\n{rows}")).unwrap();
        };
        let shared = "2026-10-28T09:00:00,alpha,1000\n";
        log(
            "history.csv",
            &format!("{shared}2026-10-28T12:00:00,alpha,1200\n"),
        );
        log(
            "history-LAPTOP.csv",
            &format!("{shared}2026-10-28T10:00:00,beta,50\n"),
        );
        log(
            "history (1).csv",
            &format!("{shared}2026-10-28T21:00:00,alpha,1500\n"),
        );
        log("history-notes.csv", "2026-10-28T22:00:00,alpha,9000\n");
        let path = dir.path().join("history.csv");
        let mut history = History::load(&path).unwrap();
        assert_eq!(history.snapshots.len(), 4, "{history:?}");
        assert_eq!(history.latest("alpha"), Some(1500));
        assert_eq!(history.latest("beta"), Some(50));
        // Only the log itself is written to.
        let before = fs::read_to_string(dir.path().join("history-LAPTOP.csv")).unwrap();
        history
            .record(&path, at(29, 9), &counts(&[("alpha", 1600), ("beta", 50)]))
            .unwrap();
        assert!(fs::read_to_string(&path).unwrap().ends_with("alpha,1600\n"));
        let after = fs::read_to_string(dir.path().join("history-LAPTOP.csv")).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn reads_logs_started_before_ids() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.csv");
        fs::write(
            &path,
            "timestamp,project,words\n2026-10-28T09:00:00,sample-story,1000\n2026-10-28T21:00:00,sample-story,1400\n",
        )
        .unwrap();
        let mut history = History::load(&path).unwrap();
        assert_eq!(history.latest("sample-story"), Some(1400));
        assert_eq!(history.written_on(at(28, 0).date(), None), 400);
        history
            .record(&path, at(29, 9), &counts(&[("k3x9q2mw", 1500)]))
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("timestamp,project,words\n"),
            "the log is appended to, never rewritten"
        );
        assert!(text.ends_with("2026-10-29T09:00:00,k3x9q2mw,1500\n"));
    }

    #[test]
    fn daily_totals_and_streaks() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.csv");
        let mut history = History::default();
        history
            .record(&path, at(25, 9), &counts(&[("alpha", 1000)]))
            .unwrap();
        history
            .record(&path, at(26, 9), &counts(&[("alpha", 1200)]))
            .unwrap();
        history
            .record(&path, at(27, 9), &counts(&[("alpha", 1100), ("beta", 300)]))
            .unwrap();
        history
            .record(&path, at(28, 9), &counts(&[("alpha", 1400), ("beta", 500)]))
            .unwrap();
        history
            .record(&path, at(29, 9), &counts(&[("beta", 900)]))
            .unwrap();

        let daily = history.daily(None);
        assert_eq!(
            daily.get(&at(25, 0).date()),
            Some(&0),
            "the first snapshot is a baseline"
        );
        assert_eq!(daily.get(&at(26, 0).date()), Some(&200));
        assert_eq!(
            daily.get(&at(27, 0).date()),
            Some(&-100),
            "editing can remove words"
        );
        assert_eq!(daily.get(&at(28, 0).date()), Some(&500));
        assert_eq!(history.written_on(at(28, 0).date(), Some("beta")), 200);

        assert_eq!(
            history.streak(at(29, 0).date()),
            2,
            "28th and 29th; the 27th was net negative"
        );
        assert_eq!(
            history.streak(at(30, 0).date()),
            2,
            "a streak survives until the day is over"
        );
        assert_eq!(history.streak(at(31, 0).date()), 0);

        let preview = history.preview(at(29, 18), &counts(&[("beta", 1000)]));
        assert_eq!(preview.written_on(at(29, 0).date(), None), 500);
        assert_eq!(
            history.written_on(at(29, 0).date(), None),
            400,
            "preview changes nothing"
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("beta,1000"));
    }

    #[test]
    fn past_readings_fill_in_only_what_the_log_lacks() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("history.csv");
        let mut history = History::default();
        history
            .record(&path, at(28, 21), &counts(&[("alpha", 2000)]))
            .unwrap();
        let reading = |day, hour, words| Snapshot {
            at: at(day, hour),
            key: "alpha".to_string(),
            words,
        };
        let readings = [
            reading(26, 22, 1500),
            reading(25, 22, 1000),
            reading(27, 22, 1500),
            reading(28, 23, 2000),
        ];
        let missing = history.missing(&readings);
        assert_eq!(
            missing,
            [reading(25, 22, 1000), reading(26, 22, 1500)],
            "oldest first; the 27th and the 28th add nothing"
        );
        history.append(&path, missing).unwrap();
        let daily = history.daily(None);
        assert_eq!(daily.get(&at(25, 0).date()), Some(&0), "the new baseline");
        assert_eq!(daily.get(&at(26, 0).date()), Some(&500));
        assert_eq!(daily.get(&at(28, 0).date()), Some(&500));
        assert!(
            history.missing(&readings).is_empty(),
            "filling in twice adds nothing"
        );

        let reloaded = History::load(&path).unwrap();
        assert_eq!(
            reloaded.daily(None),
            daily,
            "rows out of time order read the same"
        );
        assert_eq!(reloaded.latest("alpha"), Some(2000));
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .ends_with("2026-10-28T21:00:00,alpha,2000\n2026-10-25T22:00:00,alpha,1000\n2026-10-26T22:00:00,alpha,1500\n"),
            "appended, never rewritten"
        );
    }
}
