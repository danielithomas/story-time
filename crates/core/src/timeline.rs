//! A world's timeline: its scenes and the timeline note's events, in the order they happen.
//!
//! Each scene's `when`, and each line of the timeline note (`- Year 3, day 12: the landing`), is
//! read by `when::read`. A time that leaves out its larger units ("Day 4") takes them from the scene
//! told before it in its book, or the line above it in the timeline note, and a relative time
//! ("three days after the landing") is counted from the event or scene it names. The units are
//! ranked from the order the writer puts them in, so an invented calendar needs no setting up. The
//! timeline is in order, not to scale: what it can't place is kept, with the reason, so the writer
//! can place it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{Datelike, Duration, Months, NaiveDate};

use crate::note::Note;
use crate::project::{Project, Scene};
use crate::when::{
    self, Anchor, DAY, HOUR, KNOWN_UNITS, MINUTE, MONTH, Part, Reading, SEASON, TIME_OF_DAY, WEEK,
    YEAR,
};
use crate::words::{plain_text, strip_comments};

/// One of the units the world's times are written in, largest first on the timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Lower case and singular: `year`, `ship-year`, `time of day`.
    pub key: String,
    /// As the writer first wrote it, capitalised: "Year", "Ship-year".
    pub label: String,
}

/// Where something falls on the timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Time {
    /// A value for each of the timeline's units, largest first; `None` where it says nothing.
    pub values: Vec<Option<i64>>,
    /// Just after (above zero) or just before (below) the time the values give, as with "after
    /// the landing".
    pub nudge: i64,
    pub approximate: bool,
}

impl Time {
    fn cmp(&self, other: &Time) -> Ordering {
        self.values
            .cmp(&other.values)
            .then(self.nudge.cmp(&other.nudge))
    }
}

/// Where a scene is told: its place among the scenes its book's contents list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// From 1, in reading order.
    pub position: usize,
    /// Its chapter's heading: its title, or "Chapter 3".
    pub chapter: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneEntry {
    pub path: PathBuf,
    pub name: String,
    /// The book's folder name, and its title.
    pub book: String,
    pub book_title: String,
    /// `None` for a scene the contents don't list.
    pub told: Option<Told>,
    pub pov: Option<String>,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// A line of the timeline note: what happened, as written after its time.
    Event {
        text: String,
    },
    Scene(SceneEntry),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub what: What,
    /// When it happens, as written: the scene's `when`, or the line's text before its colon.
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub entry: Entry,
    pub time: Time,
    /// The time as story-time reads it, such as "Year 3, day 15, evening".
    pub at: String,
    /// For a scene, whether it happens before the scene told just before it in its book: where
    /// the telling goes back in time.
    pub back: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undated {
    pub entry: Entry,
    /// Why it isn't on the timeline, to show the writer.
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct Timeline {
    pub units: Vec<Unit>,
    /// Everything placed, in the order it happens; things at the same time keep the order of the
    /// timeline note, then the books and their contents.
    pub placed: Vec<Placed>,
    /// Everything that couldn't be placed, in that same order.
    pub undated: Vec<Undated>,
}

impl Timeline {
    /// Leaves out the scenes of every book but the one in folder `book`, keeping the events.
    pub fn keep_book(&mut self, book: &str) {
        let keep = |what: &What| match what {
            What::Scene(scene) => scene.book == book,
            What::Event { .. } => true,
        };
        self.placed.retain(|placed| keep(&placed.entry.what));
        self.undated.retain(|undated| keep(&undated.entry.what));
    }

    /// The time as story-time reads it, such as "Year 3, day 15, evening" or "5 March 1888".
    pub fn describe(&self, time: &Time) -> String {
        describe(&self.units, time)
    }
}

enum State {
    Pending,
    Placed(Time),
    Undated(String),
}

struct Item {
    entry: Entry,
    reading: Option<Reading>,
    /// The item before it: the scene told before it in its book, or the line above it.
    previous: Option<usize>,
    /// Its names, folded, for relative times that name it.
    names: Vec<String>,
    /// A scene's file name, folded, for relative times that link to it.
    stem: Option<String>,
    state: State,
}

/// The timeline of `project`: the timeline note's events and every book's scenes.
pub fn timeline(project: &Project) -> Result<Timeline> {
    let mut items = Vec::new();
    for (when, text) in events(&project.timeline_path())? {
        let previous = items.len().checked_sub(1);
        items.push(Item {
            reading: when.as_deref().and_then(when::read),
            names: vec![name_key(&text)],
            entry: Entry {
                what: What::Event { text },
                when,
            },
            previous,
            stem: None,
            state: State::Pending,
        });
    }
    for book in project.books()? {
        let contents = book.contents()?;
        let mut previous = None;
        let mut position = 0;
        let mut add = |items: &mut Vec<Item>, scene: &Scene, told: Option<Told>| {
            let when = scene.when().filter(|when| !when.trim().is_empty());
            let mut names = vec![name_key(&scene.title())];
            names.extend(scene.note.aliases().iter().map(|alias| name_key(alias)));
            names.dedup();
            let placed = told.is_some();
            items.push(Item {
                reading: when.as_deref().and_then(when::read),
                entry: Entry {
                    what: What::Scene(SceneEntry {
                        path: scene.note.path.clone(),
                        name: scene.title(),
                        book: book.slug.clone(),
                        book_title: book.title(),
                        told,
                        pov: scene.pov(),
                        location: scene.location(),
                    }),
                    when,
                },
                previous: if placed { previous } else { None },
                names,
                stem: stem(&scene.note.path),
                state: State::Pending,
            });
            if placed {
                previous = Some(items.len() - 1);
            }
        };
        for chapter in contents.chapters() {
            for scene in &chapter.scenes {
                position += 1;
                let told = Told {
                    position,
                    chapter: chapter.heading(),
                };
                add(&mut items, scene, Some(told));
            }
        }
        for scene in &contents.unplaced {
            add(&mut items, scene, None);
        }
    }

    let units = rank_units(items.iter().filter_map(|item| item.reading.as_ref()));
    let ranks: HashMap<&str, usize> = units
        .iter()
        .enumerate()
        .map(|(rank, unit)| (unit.key.as_str(), rank))
        .collect();
    resolve(&mut items, &ranks, units.len());

    let mut placed = Vec::new();
    let mut undated = Vec::new();
    let mut last: HashMap<String, Time> = HashMap::new();
    for item in items {
        match item.state {
            State::Placed(time) => {
                let mut back = false;
                if let What::Scene(scene) = &item.entry.what
                    && scene.told.is_some()
                {
                    back = last
                        .get(&scene.book)
                        .is_some_and(|before| time.cmp(before) == Ordering::Less);
                    last.insert(scene.book.clone(), time.clone());
                }
                placed.push(Placed {
                    at: describe(&units, &time),
                    entry: item.entry,
                    time,
                    back,
                });
            }
            State::Undated(reason) => undated.push(Undated {
                entry: item.entry,
                reason,
            }),
            State::Pending => unreachable!("resolve leaves nothing pending"),
        }
    }
    placed.sort_by(|a, b| a.time.cmp(&b.time));
    Ok(Timeline {
        units,
        placed,
        undated,
    })
}

/// The timeline note's events: each top-level list item, as its time (before the first colon) and
/// what happened. A missing note has none.
fn events(path: &Path) -> Result<Vec<(Option<String>, String)>> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let note = Note::load(path)?;
    let body = strip_comments(&note.body);
    let mut events = Vec::new();
    for line in body.lines() {
        let Some(item) = list_item(line) else {
            continue;
        };
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        match item.split_once(": ") {
            Some((when, text)) if !when.trim().is_empty() && !text.trim().is_empty() => {
                events.push((Some(when.trim().to_string()), text.trim().to_string()))
            }
            _ => events.push((None, item.trim_end_matches(':').to_string())),
        }
    }
    Ok(events)
}

/// The text of a top-level list item (`- `, `* `, `+ ` or `1. `), or `None` for any other line.
fn list_item(line: &str) -> Option<&str> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest);
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    line[digits..]
        .strip_prefix(". ")
        .or_else(|| line[digits..].strip_prefix(") "))
}

fn stem(path: &Path) -> Option<String> {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
}

/// A name as relative times match it: plain text, lower case, without a leading article or
/// punctuation at the ends.
fn name_key(name: &str) -> String {
    let plain = plain_text(name).to_lowercase().replace('’', "'");
    let words: Vec<&str> = plain
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    let words = match words.first() {
        Some(&("the" | "a" | "an")) if words.len() > 1 => &words[1..],
        _ => &words[..],
    };
    words.join(" ")
}

/// The units the world's times use, largest first: those story-time knows in their usual order,
/// and the others where the writer puts them ("Cycle 7, shift 2" makes a cycle larger than a shift).
fn rank_units<'a>(readings: impl Iterator<Item = &'a Reading>) -> Vec<Unit> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut edges: HashSet<(String, String)> = HashSet::new();
    let known = |unit: &str| KNOWN_UNITS.iter().position(|known| *known == unit);
    for reading in readings {
        let by = reading
            .relative
            .as_ref()
            .map(|relative| relative.by.as_slice())
            .unwrap_or_default();
        for run in [reading.parts.as_slice(), by] {
            for part in run {
                if !seen.iter().any(|(unit, _)| *unit == part.unit) {
                    seen.push((part.unit.clone(), label(part)));
                }
            }
            for pair in run.windows(2) {
                let (a, b) = (&pair[0].unit, &pair[1].unit);
                if a != b && (known(a).is_none() || known(b).is_none()) {
                    edges.insert((a.clone(), b.clone()));
                }
            }
        }
    }
    // Known units keep their usual order; another sits with a known unit it ends in ("ship-year"
    // with years), or else after them all.
    let tie = |unit: &str, first: usize| {
        let rank = known(unit)
            .or_else(|| {
                let last = unit.rsplit(['-', ' ']).next().unwrap_or(unit);
                known(last)
            })
            .unwrap_or(KNOWN_UNITS.len());
        (rank, known(unit).is_none(), first)
    };
    let mut left: Vec<usize> = (0..seen.len()).collect();
    let mut ranked = Vec::new();
    while !left.is_empty() {
        let larger_than = |i: usize, j: usize| {
            let (a, b) = (&seen[i].0, &seen[j].0);
            match (known(a), known(b)) {
                (Some(x), Some(y)) => x < y,
                _ => edges.contains(&(a.clone(), b.clone())),
            }
        };
        let free: Vec<usize> = left
            .iter()
            .copied()
            .filter(|&j| !left.iter().any(|&i| i != j && larger_than(i, j)))
            .collect();
        // A contradiction (a cycle) is broken by taking the best-placed unit anyway.
        let pool = if free.is_empty() { &left } else { &free };
        let next = *pool
            .iter()
            .min_by_key(|&&i| tie(&seen[i].0, i))
            .expect("units are left");
        left.retain(|&i| i != next);
        ranked.push(next);
    }
    ranked
        .into_iter()
        .map(|i| Unit {
            key: seen[i].0.clone(),
            label: seen[i].1.clone(),
        })
        .collect()
}

fn label(part: &Part) -> String {
    let written = match part.unit.as_str() {
        TIME_OF_DAY => "time of day",
        SEASON => "season",
        MONTH => "month",
        _ => part.written.as_str(),
    };
    capitalise(written)
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

enum Outcome {
    Wait,
    Done(State),
}

/// Places every item it can, in as many passes as it takes for times that count from others.
fn resolve(items: &mut [Item], ranks: &HashMap<&str, usize>, size: usize) {
    loop {
        let mut progress = false;
        for i in 0..items.len() {
            if !matches!(items[i].state, State::Pending) {
                continue;
            }
            if let Outcome::Done(state) = attempt(items, i, ranks, size) {
                items[i].state = state;
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    for item in items.iter_mut() {
        if matches!(item.state, State::Pending) {
            item.state = State::Undated(
                "it counts from something that counts back from it, so neither can be placed"
                    .to_string(),
            );
        }
    }
}

fn attempt(items: &[Item], i: usize, ranks: &HashMap<&str, usize>, size: usize) -> Outcome {
    let item = &items[i];
    let is_scene = matches!(item.entry.what, What::Scene(_));
    let Some(reading) = &item.reading else {
        let reason = match (&item.entry.when, is_scene) {
            (None, true) => "it has no `when`".to_string(),
            (None, false) => {
                "it has no time: write it as `- Year 3, day 12: what happened`".to_string()
            }
            (Some(_), _) => "story-time can't read its time".to_string(),
        };
        return Outcome::Done(State::Undated(reason));
    };

    // The time it carries on from, or counts from with "later".
    let previous = || -> Result<Option<&Time>, ()> {
        let mut at = item.previous;
        while let Some(p) = at {
            match &items[p].state {
                State::Placed(time) => return Ok(Some(time)),
                State::Undated(_) => at = items[p].previous,
                State::Pending => return Err(()),
            }
        }
        Ok(None)
    };

    let Some(relative) = &reading.relative else {
        let mut values = vec![None; size];
        for part in &reading.parts {
            values[ranks[part.unit.as_str()]] = Some(part.value);
        }
        let largest = values.iter().position(Option::is_some).unwrap_or(size);
        if largest > 0 {
            match previous() {
                Err(()) => return Outcome::Wait,
                Ok(Some(base)) => values[..largest].copy_from_slice(&base.values[..largest]),
                Ok(None) => {}
            }
        }
        return Outcome::Done(State::Placed(Time {
            values,
            nudge: 0,
            approximate: reading.approximate,
        }));
    };

    let base = match &relative.from {
        Anchor::Previous => match previous() {
            Err(()) => return Outcome::Wait,
            Ok(Some(base)) => base,
            Ok(None) => {
                let reason = if is_scene && item.previous.is_none() {
                    "it counts from the scene before it, but nothing before it in its book has a time"
                } else {
                    "it counts from what comes before it, but nothing before it has a time"
                };
                return Outcome::Done(State::Undated(reason.to_string()));
            }
        },
        Anchor::Linked { target, text } => {
            let target = target.rsplit('/').next().unwrap_or(target).to_lowercase();
            let target = target.strip_suffix(".md").unwrap_or(&target);
            let linked = items
                .iter()
                .enumerate()
                .position(|(j, other)| j != i && other.stem.as_deref() == Some(target));
            match linked {
                Some(j) => match base_of(items, j, text) {
                    Ok(base) => base,
                    Err(outcome) => return outcome,
                },
                None => match named(items, i, text) {
                    Ok(base) => base,
                    Err(outcome) => return outcome,
                },
            }
        }
        Anchor::Named(name) => match named(items, i, name) {
            Ok(base) => base,
            Err(outcome) => return outcome,
        },
    };
    let mut time = base.clone();
    time.approximate |= reading.approximate;
    count(
        &mut time,
        &relative.by,
        relative.after,
        &reading.parts,
        ranks,
    );
    Outcome::Done(State::Placed(time))
}

/// The time of the event or scene called `name`.
fn named<'a>(items: &'a [Item], i: usize, name: &str) -> Result<&'a Time, Outcome> {
    let key = name_key(name);
    let find = |matches: &dyn Fn(&str) -> bool| -> Vec<usize> {
        items
            .iter()
            .enumerate()
            .filter(|(j, other)| *j != i && other.names.iter().any(|n| matches(n)))
            .map(|(j, _)| j)
            .collect()
    };
    // The same name, else one that starts with it, else the only one with its words in it.
    let mut found = find(&|n| n == key);
    if found.is_empty() {
        let start = format!("{key} ");
        found = find(&|n| n.starts_with(&start));
    }
    if found.is_empty() && !key.is_empty() {
        let inside = format!(" {key} ");
        found = find(&|n| format!(" {n} ").contains(&inside));
    }
    match found.as_slice() {
        [j] => base_of(items, *j, name),
        [] => Err(Outcome::Done(State::Undated(format!(
            "it counts from “{name}”, but nothing on the timeline is called that"
        )))),
        _ => Err(Outcome::Done(State::Undated(format!(
            "it counts from “{name}”, but more than one thing on the timeline is called that"
        )))),
    }
}

fn base_of<'a>(items: &'a [Item], j: usize, name: &str) -> Result<&'a Time, Outcome> {
    match &items[j].state {
        State::Placed(time) => Ok(time),
        State::Pending => Err(Outcome::Wait),
        State::Undated(_) => Err(Outcome::Done(State::Undated(format!(
            "it counts from “{name}”, which isn't on the timeline itself"
        )))),
    }
}

/// Moves `time` on by `by` (back, for negative amounts), then sets `parts`. What's smaller than
/// the units counted or set is dropped, since the writer didn't give it: three days after an
/// evening is a day, not an evening. Minutes count with hours, as on a clock.
fn count(time: &mut Time, by: &[Part], after: bool, parts: &[Part], ranks: &HashMap<&str, usize>) {
    let rank = |unit: &str| ranks.get(unit).copied();
    // The rank to drop below when `unit` is counted.
    let counted = |unit: &str, values: &[Option<i64>]| {
        let minute = rank(MINUTE).filter(|&m| values[m].is_some());
        match unit {
            HOUR | MINUTE => minute.or(rank(unit)),
            WEEK => rank(DAY),
            _ => rank(unit),
        }
    };
    let mut finest: Option<usize> = None;
    if by.is_empty() {
        time.nudge += if after { 1 } else { -1 };
    } else if count_real(time, by, ranks) {
        for part in by {
            finest = finest.max(counted(&part.unit, &time.values));
        }
    } else {
        for part in by {
            match rank(&part.unit) {
                Some(r) if time.values[r].is_some() => {
                    time.values[r] = time.values[r].map(|value| value + part.value);
                    finest = finest.max(counted(&part.unit, &time.values));
                }
                _ => time.nudge += part.value.signum(),
            }
        }
        // A clock that goes past midnight moves the day on.
        if let (Some(h), Some(d)) = (rank(HOUR), rank(DAY))
            && let (Some(hour), Some(day)) = (time.values[h], time.values[d])
        {
            time.values[h] = Some(hour.rem_euclid(24));
            time.values[d] = Some(day + hour.div_euclid(24));
        }
        if let (Some(h), Some(t)) = (rank(HOUR), rank(TIME_OF_DAY))
            && let Some(hour) = time.values[h]
        {
            time.values[t] = Some(when::time_of_day_at(hour));
        }
    }
    let mut set = HashSet::new();
    for part in parts {
        if let Some(r) = rank(&part.unit) {
            time.values[r] = Some(part.value);
            set.insert(r);
            finest = finest.max(Some(r));
        }
    }
    if let Some(finest) = finest {
        for (r, value) in time.values.iter_mut().enumerate().skip(finest + 1) {
            if !set.contains(&r) {
                *value = None;
            }
        }
    }
}

/// Counts on a real date by the real calendar, so 30 March and three days is 2 April. Gives
/// false, leaving `time` alone, when it isn't a real date or `by` isn't in its units.
fn count_real(time: &mut Time, by: &[Part], ranks: &HashMap<&str, usize>) -> bool {
    let rank = |unit: &str| ranks.get(unit).copied();
    let (Some(y), Some(m), Some(d)) = (rank(YEAR), rank(MONTH), rank(DAY)) else {
        return false;
    };
    let (Some(year), Some(month), Some(day)) = (time.values[y], time.values[m], time.values[d])
    else {
        return false;
    };
    let Some(mut date) = i32::try_from(year).ok().and_then(|year| {
        NaiveDate::from_ymd_opt(year, u32::try_from(month).ok()?, u32::try_from(day).ok()?)
    }) else {
        return false;
    };
    let hour = rank(HOUR).and_then(|h| time.values[h]);
    let minute = rank(MINUTE).and_then(|m| time.values[m]);
    let mut minutes = hour.map(|hour| hour * 60 + minute.unwrap_or(0));
    for part in by {
        let v = part.value;
        let moved = match part.unit.as_str() {
            YEAR | MONTH => {
                let months = v.unsigned_abs() * if part.unit == YEAR { 12 } else { 1 };
                let months = Months::new(u32::try_from(months).unwrap_or(u32::MAX));
                if v < 0 {
                    date.checked_sub_months(months)
                } else {
                    date.checked_add_months(months)
                }
            }
            WEEK => date.checked_add_signed(Duration::days(v * 7)),
            DAY => date.checked_add_signed(Duration::days(v)),
            HOUR | MINUTE if minutes.is_some() => {
                let total = minutes.unwrap_or(0) + if part.unit == HOUR { v * 60 } else { v };
                minutes = Some(total.rem_euclid(24 * 60));
                date.checked_add_signed(Duration::days(total.div_euclid(24 * 60)))
            }
            _ => None,
        };
        match moved {
            Some(moved) => date = moved,
            None => return false,
        }
    }
    time.values[y] = Some(i64::from(date.year()));
    time.values[m] = Some(i64::from(date.month()));
    time.values[d] = Some(i64::from(date.day()));
    if let (Some(total), Some(h)) = (minutes, rank(HOUR)) {
        time.values[h] = Some(total / 60);
        if let Some(mi) = rank(MINUTE) {
            time.values[mi] = Some(total % 60);
        }
        if let Some(t) = rank(TIME_OF_DAY) {
            time.values[t] = Some(when::time_of_day_at(total / 60));
        }
    }
    true
}

/// A time as story-time reads it: "Year 3, day 15, evening", "5 March 1888, 14:30".
fn describe(units: &[Unit], time: &Time) -> String {
    let value = |key: &str| {
        units
            .iter()
            .position(|unit| unit.key == key)
            .and_then(|r| time.values[r])
    };
    let mut pieces: Vec<String> = Vec::new();
    let mut done: HashSet<&str> = HashSet::new();
    // A real date, or a month in a year.
    if let (Some(year), Some(month)) = (value(YEAR), value(MONTH))
        && (1..=12).contains(&month)
        && year.abs() >= 100
    {
        let date = match value(DAY) {
            Some(day) => format!("{day} {} {year}", when::month_name(month)),
            None => format!("{} {year}", when::month_name(month)),
        };
        let first = units
            .iter()
            .position(|unit| [YEAR, MONTH, DAY].contains(&unit.key.as_str()))
            .unwrap_or(0);
        for (r, unit) in units.iter().enumerate().take(first) {
            if let Some(v) = time.values[r] {
                pieces.push(format!("{} {v}", unit.label));
            }
        }
        pieces.push(date);
        done.extend([YEAR, MONTH, DAY]);
        for unit in units.iter().take(first) {
            done.insert(unit.key.as_str());
        }
    }
    let hour = value(HOUR);
    for (r, unit) in units.iter().enumerate() {
        let Some(v) = time.values[r] else {
            continue;
        };
        if done.contains(unit.key.as_str()) {
            continue;
        }
        let piece = match unit.key.as_str() {
            TIME_OF_DAY if hour.is_some() => continue,
            TIME_OF_DAY => when::time_of_day_name(v).to_string(),
            SEASON => when::season_name(v).to_string(),
            MONTH if (1..=12).contains(&v) => when::month_name(v).to_string(),
            HOUR => format!("{v:02}:{:02}", value(MINUTE).unwrap_or(0)),
            MINUTE if hour.is_some() => continue,
            _ if pieces.is_empty() => format!("{} {v}", unit.label),
            _ => format!("{} {v}", lower_first(&unit.label)),
        };
        pieces.push(piece);
    }
    capitalise(&pieces.join(", "))
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contents::Place;
    use crate::example;
    use crate::note::{PropertyValue, set_properties};
    use crate::project::{Book, Form};
    use crate::scaffold::{NewBook, NewProject, add_scene, create_project, init_vault};
    use crate::structures::FREEFORM;
    use crate::vault::Vault;
    use std::fs;
    use tempfile::TempDir;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 17).unwrap()
    }

    fn world() -> (TempDir, Vault, Project, Book) {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let spec = NewProject {
            world: None,
            book: NewBook {
                title: "The Long Voyage",
                form: Form::Novel,
                target: None,
                structure: &FREEFORM,
                premise: None,
            },
        };
        let (project, book) = create_project(&vault, &spec, today()).unwrap();
        (dir, vault, project, book)
    }

    /// Adds a scene at the end of the book, or unplaced, with a `when`.
    fn scene(vault: &Vault, project: &Project, book: &Book, name: &str, when: &str, place: Place) {
        let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
        let path = add_scene(vault, project, &book, name, place, today())
            .unwrap()
            .path;
        if !when.is_empty() {
            let text = fs::read_to_string(&path).unwrap();
            let text = set_properties(&text, &[("when", PropertyValue::Text(when.into()))]);
            fs::write(&path, text).unwrap();
        }
    }

    fn timeline_note(project: &Project, lines: &str) {
        let path = project.timeline_path();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}\n{lines}\n")).unwrap();
    }

    fn names(timeline: &Timeline) -> Vec<String> {
        timeline
            .placed
            .iter()
            .map(|placed| match &placed.entry.what {
                What::Event { text } => text.clone(),
                What::Scene(scene) => scene.name.clone(),
            })
            .collect()
    }

    fn at(timeline: &Timeline, name: &str) -> String {
        timeline
            .placed
            .iter()
            .find(|placed| match &placed.entry.what {
                What::Event { text } => text == name,
                What::Scene(scene) => scene.name == name,
            })
            .unwrap_or_else(|| panic!("{name} is placed"))
            .at
            .clone()
    }

    #[test]
    fn places_the_example_in_order() {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let now = today().and_hms_opt(9, 0, 0).unwrap();
        example::add_example(&vault, now).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let project = vault.projects().unwrap().remove(0);
        let timeline = timeline(&project).unwrap();
        assert_eq!(
            names(&timeline),
            [
                "the writer starts a bookshelf, with this example on it",
                "Welcome to the Example",
                "Scenes and Chapters",
                "Notes to Self",
                "The Inspector and the Board",
                "the writer starts a book of their own",
                "The World Bible",
                "A Scene Set Aside",
            ]
        );
        assert_eq!(at(&timeline, "Notes to Self"), "Day 1, afternoon");
        assert!(timeline.undated.is_empty());
        assert!(timeline.placed.iter().all(|placed| !placed.back));
    }

    #[test]
    fn fills_in_and_counts_times() {
        let (_dir, vault, project, book) = world();
        timeline_note(
            &project,
            "- Year -20: [[mara|Mara]] is born\n- Year 3, day 12: the landing\n- Day 40: the first harvest\n- the founding of the city\n",
        );
        scene(
            &vault,
            &project,
            &book,
            "Arrival",
            "three days after the landing",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Settling",
            "the next morning",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Childhood",
            "about 20 years earlier",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Harvest",
            "the morning after the first harvest",
            Place::End,
        );
        scene(&vault, &project, &book, "Winter", "Day 300", Place::End);
        scene(&vault, &project, &book, "Blank", "", Place::End);
        scene(&vault, &project, &book, "Lost", "after the war", Place::End);
        scene(&vault, &project, &book, "Vague", "long ago", Place::End);
        scene(
            &vault,
            &project,
            &book,
            "Birthday",
            "a year after Mara",
            Place::Unplaced,
        );
        let timeline = timeline(&project).unwrap();

        assert_eq!(at(&timeline, "the landing"), "Year 3, day 12");
        // Day 40 takes its year from the line above it.
        assert_eq!(at(&timeline, "the first harvest"), "Year 3, day 40");
        assert_eq!(at(&timeline, "Arrival"), "Year 3, day 15");
        assert_eq!(at(&timeline, "Settling"), "Year 3, day 16, morning");
        // Counted back from the scene told before it, keeping only the year it counts in.
        assert_eq!(at(&timeline, "Childhood"), "Year -17");
        let childhood = timeline
            .placed
            .iter()
            .find(|placed| placed.at == "Year -17")
            .unwrap();
        assert!(childhood.time.approximate);
        assert!(childhood.back);
        assert_eq!(at(&timeline, "Harvest"), "Year 3, day 41, morning");
        // Day 300 carries the year of the scene told before it.
        assert_eq!(at(&timeline, "Winter"), "Year 3, day 300");
        // "Mara" is in only one event's words.
        assert_eq!(at(&timeline, "Birthday"), "Year -19");
        assert_eq!(
            names(&timeline),
            [
                "[[mara|Mara]] is born",
                "Birthday",
                "Childhood",
                "the landing",
                "Arrival",
                "Settling",
                "the first harvest",
                "Harvest",
                "Winter",
            ]
        );
        let reasons: Vec<(&str, &str)> = timeline
            .undated
            .iter()
            .map(|undated| {
                let name = match &undated.entry.what {
                    What::Event { text } => text.as_str(),
                    What::Scene(scene) => scene.name.as_str(),
                };
                (name, undated.reason.as_str())
            })
            .collect();
        assert_eq!(
            reasons,
            [
                (
                    "the founding of the city",
                    "it has no time: write it as `- Year 3, day 12: what happened`"
                ),
                ("Blank", "it has no `when`"),
                (
                    "Lost",
                    "it counts from “the war”, but nothing on the timeline is called that"
                ),
                ("Vague", "story-time can't read its time"),
            ]
        );
    }

    #[test]
    fn marks_where_the_telling_goes_back() {
        let (_dir, vault, project, book) = world();
        scene(&vault, &project, &book, "Now", "Year 5, day 3", Place::End);
        scene(
            &vault,
            &project,
            &book,
            "Then",
            "Year 1, day 10",
            Place::End,
        );
        scene(&vault, &project, &book, "Then Again", "day 11", Place::End);
        scene(
            &vault,
            &project,
            &book,
            "Now Again",
            "Year 5, day 4",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Set Aside",
            "Year 2",
            Place::Unplaced,
        );
        let timeline = timeline(&project).unwrap();
        assert_eq!(
            names(&timeline),
            ["Then", "Then Again", "Set Aside", "Now", "Now Again"]
        );
        let back: Vec<&str> = timeline
            .placed
            .iter()
            .filter(|placed| placed.back)
            .map(|placed| match &placed.entry.what {
                What::Scene(scene) => scene.name.as_str(),
                What::Event { .. } => "",
            })
            .collect();
        assert_eq!(back, ["Then"]);
        let told: Vec<Option<usize>> = timeline
            .placed
            .iter()
            .map(|placed| match &placed.entry.what {
                What::Scene(scene) => scene.told.as_ref().map(|told| told.position),
                What::Event { .. } => None,
            })
            .collect();
        assert_eq!(told, [Some(2), Some(3), None, Some(1), Some(4)]);
    }

    #[test]
    fn ranks_invented_units_from_how_they_are_written() {
        let (_dir, vault, project, book) = world();
        scene(
            &vault,
            &project,
            &book,
            "Late",
            "Cycle 7, shift 2",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Early",
            "Cycle 6, shift 9",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Ship",
            "Ship-year 40, day 2",
            Place::End,
        );
        let timeline = timeline(&project).unwrap();
        let keys: Vec<&str> = timeline
            .units
            .iter()
            .map(|unit| unit.key.as_str())
            .collect();
        assert_eq!(keys, ["ship-year", "day", "cycle", "shift"]);
        assert_eq!(at(&timeline, "Early"), "Cycle 6, shift 9");
        let early = names(&timeline).iter().position(|n| n == "Early");
        let late = names(&timeline).iter().position(|n| n == "Late");
        assert!(early < late);
    }

    #[test]
    fn counts_real_dates_by_the_calendar() {
        let (_dir, vault, project, book) = world();
        timeline_note(&project, "- 30 March 1888: the wedding\n");
        scene(
            &vault,
            &project,
            &book,
            "After",
            "3 days after the wedding",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Clock",
            "1888-04-02, 23:30",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Later",
            "2 hours later",
            Place::End,
        );
        let timeline = timeline(&project).unwrap();
        assert_eq!(at(&timeline, "After"), "2 April 1888");
        assert_eq!(at(&timeline, "Clock"), "2 April 1888, 23:30");
        assert_eq!(at(&timeline, "Later"), "3 April 1888, 01:30");
        assert_eq!(names(&timeline), ["the wedding", "After", "Clock", "Later"]);
    }

    #[test]
    fn a_circle_of_relative_times_is_left_undated() {
        let (_dir, vault, project, book) = world();
        scene(
            &vault,
            &project,
            &book,
            "One",
            "a day after [[two|Two]]",
            Place::End,
        );
        scene(
            &vault,
            &project,
            &book,
            "Two",
            "a day after [[one|One]]",
            Place::End,
        );
        let timeline = timeline(&project).unwrap();
        assert!(timeline.placed.is_empty());
        assert_eq!(timeline.undated.len(), 2);
        assert!(timeline.undated[0].reason.contains("counts back from it"));
    }
}
